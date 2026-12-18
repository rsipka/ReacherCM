//! Saved secrets stand-ins for the window.
//!
//! The window (the webview) runs in a process of its own: WebKitWebProcess
//! on Linux, msedgewebview2 on Windows, WebContent on macOS. The protection
//! in `hardening` covers Reacher's own process, not that one, and a string
//! in JavaScript can never be wiped. So the saved passwords, passphrases and
//! private keys of sessions and saved credentials are not sent to it.
//!
//! Each one is swapped for a handle (`rcm-secret:` and 32 hex digits) as a
//! session or credential leaves for the window, and the secret is kept here,
//! sealed under a key held in `vault::shield`. The window passes the handle
//! around in place of the secret, as it did the secret itself: into a
//! connect, back into a save. Each command that takes one swaps it for the
//! secret again ([`resolve`]) before using it. A field the person typed into
//! holds what they typed, which goes through unchanged.
//!
//! The same secret of the same session or credential always gets the same
//! handle in one run of the app, so a tab opened before the list reloaded
//! (after a sync, a lock and unlock) still reconnects. A handle this run
//! did not hand out (one kept from a run before) is refused, never used as
//! a password or saved as one.
//!
//! Only [`reveal`] gives a secret to the window, when the person asks to see
//! one in an editor, and only while the vault is open.

use std::collections::HashMap;
use std::sync::{Mutex, OnceLock};

use chacha20poly1305::{
    aead::{Aead, KeyInit},
    XChaCha20Poly1305, XNonce,
};
use sha2::{Digest, Sha256};
use zeroize::{Zeroize, Zeroizing};

use crate::state::{AuthMethod, JumpHostConfig, ProxyConfig, RouteStep, SavedCredential, SessionConfig};
use crate::vault::shield::Shielded;

/// What every handle starts with. The frontend knows it too
/// (`src/lib/ipc/secret-handles.ts`).
pub const PREFIX: &str = "rcm-secret:";
const HEX_LEN: usize = 32;

struct Sealed {
    nonce: [u8; 24],
    bytes: Vec<u8>,
}

impl Drop for Sealed {
    fn drop(&mut self) {
        self.bytes.zeroize();
    }
}

struct Store {
    /// Seals every kept secret; itself held encrypted (see `vault::shield`).
    key: Shielded<32>,
    /// Makes this run's handles: without it a handle cannot be worked out
    /// from a session id.
    salt: Shielded<32>,
    kept: HashMap<String, Sealed>,
}

fn store() -> &'static Mutex<Store> {
    static STORE: OnceLock<Mutex<Store>> = OnceLock::new();
    STORE.get_or_init(|| {
        Mutex::new(Store {
            key: Shielded::from_fn(|k| rand::fill(&mut k[..])),
            salt: Shielded::from_fn(|k| rand::fill(&mut k[..])),
            kept: HashMap::new(),
        })
    })
}

/// Whether `value` is a handle (it may still be one this run did not make).
pub fn is_handle(value: &str) -> bool {
    value
        .strip_prefix(PREFIX)
        .is_some_and(|hex| hex.len() == HEX_LEN && hex.bytes().all(|b| b.is_ascii_hexdigit()))
}

fn handle_for(store: &Store, owner: &str, slot: &str) -> String {
    let digest = store.salt.with(|salt| {
        let mut h = Sha256::new();
        h.update(salt);
        h.update(owner.as_bytes());
        h.update([0u8]);
        h.update(slot.as_bytes());
        h.finalize()
    });
    let mut out = String::with_capacity(PREFIX.len() + HEX_LEN);
    out.push_str(PREFIX);
    for b in &digest[..HEX_LEN / 2] {
        out.push_str(&format!("{b:02x}"));
    }
    out
}

/// Keep `secret` here and put its handle in its place. Empty values and
/// handles are left as they are.
pub fn conceal(owner: &str, slot: &str, secret: &mut String) {
    if secret.is_empty() || is_handle(secret) {
        return;
    }
    let mut store = store().lock().unwrap_or_else(|e| e.into_inner());
    let handle = handle_for(&store, owner, slot);
    let nonce: [u8; 24] = rand::random();
    let bytes = store.key.with(|key| {
        XChaCha20Poly1305::new(key.into())
            .encrypt(&XNonce::from(nonce), secret.as_bytes())
            .expect("XChaCha20-Poly1305 encryption of a buffer cannot fail")
    });
    store.kept.insert(handle.clone(), Sealed { nonce, bytes });
    secret.zeroize();
    *secret = handle;
}

pub fn conceal_opt(owner: &str, slot: &str, secret: &mut Option<String>) {
    if let Some(s) = secret {
        conceal(owner, slot, s);
    }
}

fn open(handle: &str) -> Result<Zeroizing<String>, String> {
    let store = store().lock().unwrap_or_else(|e| e.into_inner());
    let sealed = store.kept.get(handle).ok_or_else(stale)?;
    let plain = store.key.with(|key| {
        XChaCha20Poly1305::new(key.into())
            .decrypt(&XNonce::from(sealed.nonce), sealed.bytes.as_slice())
            .map(Zeroizing::new)
    });
    let plain = plain.map_err(|_| stale())?;
    String::from_utf8(plain.to_vec()).map(Zeroizing::new).map_err(|_| stale())
}

fn stale() -> String {
    "A saved password is out of date here. Close this window or dialog and open it again.".to_string()
}

/// Put the secret back in place of a handle. Anything else (what the person
/// typed, an empty field) is left as it is.
pub fn resolve(value: &mut String) -> Result<(), String> {
    if !is_handle(value) {
        return Ok(());
    }
    let secret = open(value)?;
    value.clear();
    value.push_str(&secret);
    Ok(())
}

pub fn resolve_opt(value: &mut Option<String>) -> Result<(), String> {
    match value {
        Some(v) => resolve(v),
        None => Ok(()),
    }
}

pub fn resolve_all(values: &mut [String]) -> Result<(), String> {
    values.iter_mut().try_for_each(resolve)
}

/// The secret behind a handle, for an editor's "show". The caller checks
/// that the vault is open.
pub fn reveal(handle: &str) -> Result<Zeroizing<String>, String> {
    if !is_handle(handle) {
        return Err("Not a saved secret".into());
    }
    open(handle)
}

/// Every saved secret a value holds, by a name (`slot`) that stays the same
/// from one load to the next.
pub trait Secrets {
    fn each_secret(&mut self, slot: &str, f: &mut dyn FnMut(&str, &mut String));

    /// Swap every secret for a handle; `owner` is the session's or
    /// credential's id.
    fn conceal_secrets(&mut self, owner: &str) {
        self.each_secret("", &mut |slot, s| conceal(owner, slot, s));
    }

    /// Swap every handle back for its secret.
    fn resolve_secrets(&mut self) -> Result<(), String> {
        let mut result = Ok(());
        self.each_secret("", &mut |_, s| {
            if result.is_ok() {
                result = resolve(s);
            }
        });
        result
    }
}

fn slot(prefix: &str, name: &str) -> String {
    if prefix.is_empty() {
        name.to_string()
    } else {
        format!("{prefix}.{name}")
    }
}

fn each_opt(value: &mut Option<String>, name: &str, f: &mut dyn FnMut(&str, &mut String)) {
    if let Some(v) = value {
        f(name, v);
    }
}

impl Secrets for AuthMethod {
    fn each_secret(&mut self, prefix: &str, f: &mut dyn FnMut(&str, &mut String)) {
        match self {
            AuthMethod::Password { password, .. } => each_opt(password, &slot(prefix, "password"), f),
            AuthMethod::Key { passphrase, key_content, .. } => {
                each_opt(passphrase, &slot(prefix, "passphrase"), f);
                each_opt(key_content, &slot(prefix, "key_content"), f);
            }
            AuthMethod::Agent { .. } => {}
        }
    }
}

impl Secrets for ProxyConfig {
    fn each_secret(&mut self, prefix: &str, f: &mut dyn FnMut(&str, &mut String)) {
        each_opt(&mut self.password, &slot(prefix, "password"), f);
    }
}

impl Secrets for JumpHostConfig {
    fn each_secret(&mut self, prefix: &str, f: &mut dyn FnMut(&str, &mut String)) {
        self.auth_method.each_secret(&slot(prefix, "auth"), f);
    }
}

impl Secrets for SessionConfig {
    fn each_secret(&mut self, prefix: &str, f: &mut dyn FnMut(&str, &mut String)) {
        self.auth_method.each_secret(&slot(prefix, "auth"), f);
        for (i, hop) in self.jump_chain.iter_mut().flatten().enumerate() {
            hop.each_secret(&slot(prefix, &format!("jump{i}")), f);
        }
        if let Some(proxy) = &mut self.proxy {
            proxy.each_secret(&slot(prefix, "proxy"), f);
        }
        for (i, step) in self.route.iter_mut().flatten().enumerate() {
            match step {
                RouteStep::Proxy(proxy) => proxy.each_secret(&slot(prefix, &format!("route{i}")), f),
                RouteStep::Jump(jump) => jump.auth_method.each_secret(&slot(prefix, &format!("route{i}.auth")), f),
                _ => {}
            }
        }
        if let Some(rdp) = &mut self.rdp {
            each_opt(&mut rdp.gateway_password, &slot(prefix, "rdp.gateway_password"), f);
        }
        if let Some(vnc) = self.bmc.as_mut().and_then(|b| b.vnc.as_mut()) {
            each_opt(&mut vnc.password, &slot(prefix, "bmc.vnc.password"), f);
        }
        if let Some(pve) = &mut self.proxmox {
            each_opt(&mut pve.token_secret, &slot(prefix, "proxmox.token_secret"), f);
        }
        if let Some(mqtt) = &mut self.mqtt {
            each_opt(&mut mqtt.client_key, &slot(prefix, "mqtt.client_key"), f);
        }
    }

    fn conceal_secrets(&mut self, _owner: &str) {
        let owner = format!("session:{}", self.id);
        self.each_secret("", &mut |slot, s| conceal(&owner, slot, s));
    }
}

impl Secrets for SavedCredential {
    fn each_secret(&mut self, prefix: &str, f: &mut dyn FnMut(&str, &mut String)) {
        self.auth_method.each_secret(&slot(prefix, "auth"), f);
    }

    fn conceal_secrets(&mut self, _owner: &str) {
        let owner = format!("credential:{}", self.id);
        self.each_secret("", &mut |slot, s| conceal(&owner, slot, s));
    }
}

/// A session on its way to the window.
pub fn conceal_session(session: &mut SessionConfig) {
    session.conceal_secrets("");
}

pub fn conceal_sessions(sessions: &mut [SessionConfig]) {
    sessions.iter_mut().for_each(conceal_session);
}

pub fn conceal_credential(credential: &mut SavedCredential) {
    credential.conceal_secrets("");
}

/// For an editor's "show": the secret behind a handle, while the vault is
/// open. Anything that is not a handle comes back as it is.
#[tauri::command]
pub async fn secret_reveal(state: tauri::State<'_, crate::state::AppState>, handle: String) -> Result<String, String> {
    if !is_handle(&handle) {
        return Ok(handle);
    }
    if state.vault_manager.lock().await.is_locked() {
        return Err("Vault is locked".into());
    }
    reveal(&handle).map(|s| s.to_string())
}

/// Which of `values` hold the same secret: for each, the index of the first
/// value equal to it. A handle stands for its secret; anything else, and a
/// handle this run did not make, stands for itself.
pub fn groups(values: &[String]) -> Vec<usize> {
    let opened: Vec<Zeroizing<String>> = values
        .iter()
        .map(|v| if is_handle(v) { open(v).unwrap_or_else(|_| Zeroizing::new(v.clone())) } else { Zeroizing::new(v.clone()) })
        .collect();
    (0..opened.len())
        .map(|i| (0..=i).find(|&j| *opened[j] == *opened[i]).unwrap_or(i))
        .collect()
}

/// For Compare: which saved secrets are the same, without any of them
/// going to the window (see [`groups`]). Only while the vault is open.
#[tauri::command]
pub async fn secret_groups(state: tauri::State<'_, crate::state::AppState>, values: Vec<String>) -> Result<Vec<usize>, String> {
    if values.len() > 2000 {
        return Err("Too many values to compare".into());
    }
    if state.vault_manager.lock().await.is_locked() {
        return Err("Vault is locked".into());
    }
    Ok(groups(&values))
}

#[cfg(test)]
#[path = "secret_handles_tests.rs"]
mod tests;
