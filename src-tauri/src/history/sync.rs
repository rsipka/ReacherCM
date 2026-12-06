//! Terminal history sync through the Reacher CM account.
//!
//! Off unless this device opts in (Settings → Terminal → Session history).
//! Each cycle runs after the vault sync loop: it downloads what other
//! devices sent since the cursor this file committed, merges it, then
//! uploads local changes in batches. Records are sealed with a key derived
//! from the personal vault, so the relay only sees ciphertext.

use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::Mutex;

use serde::Serialize;
use tauri::Emitter;

use crate::vault::{error::VaultError, manager::VaultManager, sync_engine::Backend};

use super::store::sync::{OutgoingChange, Sent};
use super::sync_cipher::Change;
use super::sync_remote::{Pull, Push, Remote};
use super::with_store;

/// Pages and batches one cycle moves at most; the rest waits a minute.
const MAX_ROUNDS: usize = 32;

static CHANGED: tokio::sync::Notify = tokio::sync::Notify::const_new();

static ENABLED: AtomicBool = AtomicBool::new(false);
static STATUS: Mutex<Status> = Mutex::new(Status { last_sync: None, error: None });

#[derive(Clone, Debug, Default, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct Status {
    /// When a cycle last finished, in ms.
    pub last_sync: Option<i64>,
    pub error: Option<String>,
}

pub fn set_enabled(enabled: bool) {
    let was = ENABLED.swap(enabled, Ordering::SeqCst);
    if !enabled {
        *status() = Status::default();
    } else if !was {
        request_upload();
    }
}

pub(crate) fn request_upload() {
    if ENABLED.load(Ordering::SeqCst) {
        CHANGED.notify_one();
    }
}

pub(crate) async fn upload_requested() {
    CHANGED.notified().await;
}

pub fn current_status() -> Status {
    status().clone()
}

fn status() -> std::sync::MutexGuard<'static, Status> {
    STATUS.lock().unwrap_or_else(|e| e.into_inner())
}

/// One sync cycle, if this device opted in. Errors land in the status.
pub async fn run(app: &tauri::AppHandle, vaults: &tokio::sync::Mutex<VaultManager>) {
    if !ENABLED.load(Ordering::SeqCst) {
        return;
    }
    let target = match vaults.lock().await.history_sync_target() {
        Ok(Some(target)) => target,
        Ok(None) => {
            status().error = Some("needs_account".into());
            return;
        }
        // Nothing to do until the vault unlocks; keep the last result.
        Err(VaultError::Locked) => return,
        Err(e) => {
            status().error = Some(e.to_string());
            return;
        }
    };
    let Backend::Account(account) = target.backend else { return };
    let mut downloaded = false;
    let result = match Remote::new(account, &target.key) {
        Ok(remote) => exchange(app, &remote, &mut downloaded).await,
        Err(e) => Err(e),
    };
    // A later page or upload can fail after earlier pages have already
    // committed. Refresh readers for those committed changes as well.
    if downloaded {
        let _ = app.emit("history-synced", ());
    }
    if !ENABLED.load(Ordering::SeqCst) {
        return;
    }
    let mut status = status();
    match result {
        Ok(()) => {
            status.last_sync = Some(super::now());
            status.error = None;
        }
        Err(e) if e.contains("vault is locked") => {}
        Err(e) => {
            tracing::warn!("Terminal history sync: {e}");
            status.error = Some(e);
        }
    }
}

async fn exchange(app: &tauri::AppHandle, remote: &Remote, downloaded: &mut bool) -> Result<(), String> {
    let ns = remote.namespace().to_string();
    for _ in 0..MAX_ROUNDS {
        download(app, remote, &ns, downloaded).await?;
        let cursor = with_store(app, async |s| s.history_cursor(&ns).await).await?;
        let outgoing = with_store(app, async |s| s.history_outgoing().await).await?;
        if outgoing.is_empty() {
            return Ok(());
        }
        let mut envelopes = Vec::new();
        let mut sent = Vec::new();
        let mut skipped = Vec::new();
        for item in outgoing {
            let mark = item.sent();
            let change = match item.change {
                OutgoingChange::Entry(entry) => Change::Entry(entry),
                OutgoingChange::Deletion(deletion) => Change::Deletion(deletion),
            };
            match remote.seal(&change) {
                Ok(envelope) => {
                    envelopes.push(envelope);
                    sent.push(mark);
                }
                // Too large for the relay: it stays on this device only.
                Err(e) => {
                    tracing::debug!("Terminal history record not synced: {e}");
                    skipped.push(mark);
                }
            }
        }
        if !skipped.is_empty() {
            with_store(app, async |s| s.history_skip(&skipped).await).await?;
        }
        if envelopes.is_empty() {
            continue;
        }
        match remote.push(&cursor, &envelopes).await? {
            Push::Accepted(next) => {
                let sent: Vec<Sent> = sent;
                with_store(app, async |s| s.history_ack(&ns, &cursor, &next, &sent).await).await?;
            }
            // Another device wrote first: download its records, then retry.
            Push::Conflict => {}
        }
    }
    Ok(())
}

/// Download pages until the relay has nothing newer.
async fn download(app: &tauri::AppHandle, remote: &Remote, ns: &str, downloaded: &mut bool) -> Result<(), String> {
    for _ in 0..MAX_ROUNDS {
        with_store(app, async |s| s.history_bootstrap(ns).await).await?;
        let cursor = with_store(app, async |s| s.history_cursor(ns).await).await?;
        match remote.pull(&cursor).await? {
            Pull::Page { cursor: next, entries, deletions, has_more } => {
                with_store(app, async |s| s.merge_history_page(ns, &cursor, &next, &entries, &deletions).await).await?;
                *downloaded |= !entries.is_empty() || !deletions.is_empty();
                if !has_more {
                    return Ok(());
                }
            }
            // The relay lost its place (a server restore): replay from zero,
            // offering everything here again.
            Pull::ServerReset => {
                with_store(app, async |s| s.reset_history_cursor(ns, &cursor).await).await?;
            }
        }
    }
    Ok(())
}
