//! Change hints from the account server. Authoritative state lives in the
//! existing preference, vault and history sync paths.
use std::sync::{LazyLock, Mutex};
use std::time::{Duration, Instant};

use reqwest::{StatusCode, header};
use serde::Serialize;
use tauri::{Emitter, Manager};
use tokio::sync::{Notify, watch};

use crate::ipc::sync_account_commands::{self, AccountView};

static ACTIVE: LazyLock<watch::Sender<Option<AccountView>>> =
    LazyLock::new(|| watch::channel(None).0);
static PENDING: Mutex<Option<(AccountView, Changes)>> = Mutex::new(None);
static WAKE: Notify = Notify::const_new();

#[derive(Clone, Copy, Default)]
pub(crate) struct Changes {
    pub preferences: bool,
    pub personal: bool,
    pub organization: bool,
    pub organization_vault: Option<(uuid::Uuid, uuid::Uuid)>,
    pub history: bool,
    /// Another device of the account asked for vault access.
    pub device_links: bool,
}

impl Changes {
    const ALL: Self = Self {
        preferences: true,
        personal: true,
        organization: true,
        organization_vault: None,
        history: true,
        device_links: true,
    };

    fn merge(&mut self, other: Self) {
        self.preferences |= other.preferences;
        self.personal |= other.personal;
        self.organization |= other.organization;
        self.history |= other.history;
        self.device_links |= other.device_links;
        if self.organization
            || matches!(
                (self.organization_vault, other.organization_vault),
                (Some(current), Some(incoming)) if current != incoming
            )
        {
            self.organization = true;
            self.organization_vault = None;
        } else if self.organization_vault.is_none() {
            self.organization_vault = other.organization_vault;
        }
    }
}

#[derive(Clone, Serialize)]
#[serde(rename_all = "camelCase")]
struct MetadataHint<'a> {
    account: &'a AccountView,
    preferences: bool,
    organization: bool,
}

#[tauri::command]
pub(crate) fn sync_account_event_state(
    window: tauri::WebviewWindow,
    active: bool,
    catch_up: bool,
    reconnect: bool,
) -> Result<(), &'static str> {
    if window.label() != "main" {
        return Ok(());
    }
    let account = if active {
        sync_account_commands::account_status()?
    } else {
        None
    };
    ACTIVE.send_if_modified(|previous| {
        if *previous == account {
            return reconnect && account.is_some();
        }
        *previous = account.clone();
        true
    });
    if let Some(account) = account.filter(|_| catch_up) {
        queue(&account, Changes::ALL, window.app_handle());
    }
    Ok(())
}

fn queue(account: &AccountView, changes: Changes, app: &tauri::AppHandle) {
    if ACTIVE.borrow().as_ref() != Some(account) {
        return;
    }
    if changes.preferences || changes.organization {
        let _ = app.emit(
            "sync-account-changed",
            MetadataHint {
                account,
                preferences: changes.preferences,
                organization: changes.organization,
            },
        );
    }
    if changes.device_links {
        let _ = app.emit("sync-vault-requests", account);
    }
    if changes.personal
        || changes.organization
        || changes.organization_vault.is_some()
        || changes.history
    {
        let mut pending = PENDING.lock().unwrap_or_else(|e| e.into_inner());
        if ACTIVE.borrow().as_ref() != Some(account) {
            return;
        }
        match pending.as_mut() {
            Some((prior, p)) if prior == account => p.merge(changes),
            _ => *pending = Some((account.clone(), changes)),
        }
        WAKE.notify_one();
    }
}

pub(crate) async fn next() -> Option<(AccountView, Changes)> {
    WAKE.notified().await;
    let pending = PENDING.lock().unwrap_or_else(|e| e.into_inner()).take()?;
    (ACTIVE.borrow().as_ref() == Some(&pending.0)
        && sync_account_commands::account_status()
            .ok()
            .flatten()
            .as_ref()
            == Some(&pending.0))
    .then_some(pending)
}

pub(crate) async fn listen(app: tauri::AppHandle) {
    let mut desired = ACTIVE.subscribe();
    let mut failures = 0u32;
    let mut check_capability = true;
    loop {
        let account = desired.borrow_and_update().clone();
        let Some(account) = account else {
            if desired.changed().await.is_err() {
                return;
            }
            failures = 0;
            check_capability = true;
            continue;
        };
        let started = Instant::now();
        let end = tokio::select! {
            _ = desired.changed() => {
                failures = 0;
                check_capability = true;
                continue;
            }
            end = async {
                if check_capability {
                    match sync_account_commands::supports_event_stream(&account).await {
                        Ok(true) => check_capability = false,
                        Ok(false) => return End::Unsupported,
                        Err(_) => return End::Disconnected,
                    }
                }
                receive(&account, &app).await
            } => end,
        };
        if started.elapsed() > Duration::from_secs(30) {
            failures = 0;
        }
        let delay = match end {
            End::Unsupported => {
                check_capability = true;
                Duration::from_secs(300)
            }
            End::Disconnected => {
                let seconds = (1 << failures.min(6)).min(60) + u64::from(rand::random::<u8>() % 3);
                failures = failures.saturating_add(1);
                Duration::from_secs(seconds)
            }
        };
        tokio::select! {
            _ = tokio::time::sleep(delay) => {},
            _ = desired.changed() => { failures = 0; check_capability = true; },
        }
    }
}

enum End {
    Unsupported,
    Disconnected,
}

async fn receive(account: &AccountView, app: &tauri::AppHandle) -> End {
    let mut response = match sync_account_commands::event_stream(account).await {
        Ok(response) => response,
        Err(_) => return End::Disconnected,
    };
    match response.status() {
        StatusCode::NOT_FOUND | StatusCode::METHOD_NOT_ALLOWED | StatusCode::NOT_IMPLEMENTED => {
            return End::Unsupported;
        }
        StatusCode::OK => {}
        _ => return End::Disconnected,
    }
    if !response
        .headers()
        .get(header::CONTENT_TYPE)
        .and_then(|v| v.to_str().ok())
        .is_some_and(|v| v.split(';').next() == Some("text/event-stream"))
    {
        return End::Unsupported;
    }
    let mut decoder = Decoder::default();
    while let Ok(Some(chunk)) = response.chunk().await {
        if !decoder.feed(&chunk, |changes| queue(account, changes, app)) {
            break;
        }
    }
    End::Disconnected
}

#[derive(Default)]
struct Decoder {
    line: Vec<u8>,
    event: Event,
    data: Option<Changes>,
}

#[derive(Default)]
enum Event {
    #[default]
    Ignore,
    Ready,
    Sync,
}

impl Decoder {
    fn feed(&mut self, bytes: &[u8], mut emit: impl FnMut(Changes)) -> bool {
        for &byte in bytes {
            if byte != b'\n' {
                if self.line.len() >= 1024 {
                    return false;
                }
                self.line.push(byte);
                continue;
            }
            let line = self.line.strip_suffix(b"\r").unwrap_or(&self.line);
            if line.is_empty() {
                let data = self.data.take();
                match std::mem::take(&mut self.event) {
                    Event::Ready if data.is_some() => emit(Changes::ALL),
                    Event::Sync => {
                        if let Some(changes) = data {
                            emit(changes);
                        }
                    }
                    _ => {}
                }
            } else if let Some(value) = line.strip_prefix(b"event:") {
                self.event = match value.strip_prefix(b" ").unwrap_or(value) {
                    b"ready" => Event::Ready,
                    b"sync" => Event::Sync,
                    _ => Event::Ignore,
                };
            } else if let Some(value) = line.strip_prefix(b"data:") {
                let mut changes = self.data.unwrap_or_default();
                for part in value.split(|b| b.is_ascii_whitespace()) {
                    match part {
                        b"preferences" => changes.preferences = true,
                        b"personal_vaults" => changes.personal = true,
                        b"organization_vaults" => {
                            changes.organization = true;
                            changes.organization_vault = None;
                        }
                        b"terminal_history" => changes.history = true,
                        b"device_links" => changes.device_links = true,
                        _ => {
                            if let Some(target) = part
                                .strip_prefix(b"organization_vault:")
                                .and_then(|value| std::str::from_utf8(value).ok())
                                .and_then(|value| value.split_once('/'))
                                .and_then(|(org, vault)| {
                                    Some((
                                        uuid::Uuid::try_parse(org).ok()?,
                                        uuid::Uuid::try_parse(vault).ok()?,
                                    ))
                                })
                            {
                                changes.merge(Changes {
                                    organization_vault: Some(target),
                                    ..Changes::default()
                                });
                            }
                        }
                    }
                }
                self.data = Some(changes);
            }
            self.line.clear();
        }
        true
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn decodes_fragmented_and_coalesced_events() {
        let mut decoder = Decoder::default();
        let mut events = Vec::new();
        assert!(decoder.feed(b": heartbeat\r\n\r\nevent: read", |e| events.push(e)));
        assert!(events.is_empty());
        assert!(decoder.feed(
            b"y\r\ndata: {}\r\n\r\nevent: sync\ndata: personal_vaults terminal_",
            |e| events.push(e)
        ));
        assert_eq!(events.len(), 1);
        assert!(
            events[0].preferences
                && events[0].personal
                && events[0].organization
                && events[0].history
        );
        assert!(decoder.feed(
            b"history unknown\n\nevent: ignored\ndata: preferences\n\n",
            |e| events.push(e)
        ));
        assert_eq!(events.len(), 2);
        assert!(
            events[1].personal
                && events[1].history
                && !events[1].preferences
                && !events[1].organization
        );
        assert!(!decoder.feed(&[b'x'; 1025], |_| panic!("overlong event dispatched")));
    }
    #[test]
    fn device_link_hint_is_its_own_change() {
        let mut decoder = Decoder::default();
        let mut events = Vec::new();
        assert!(decoder.feed(b"event: sync\ndata: device_links\n\n", |e| events.push(e)));
        assert_eq!(events.len(), 1);
        assert!(events[0].device_links && !events[0].personal && !events[0].preferences);
    }

    #[test]
    fn exact_vault_hint_is_scoped_and_coalesces_to_catch_up() {
        let data = b"event: sync\ndata: organization_vault:10000000-0000-4000-8000-000000000001/10000000-0000-4000-8000-000000000002\n\n";
        let org = uuid::Uuid::from_u128(0x10000000000040008000000000000001);
        let vault = uuid::Uuid::from_u128(0x10000000000040008000000000000002);
        let mut decoder = Decoder::default();
        let mut received = Changes::default();
        assert!(decoder.feed(data, |hint| received.merge(hint)));
        assert_eq!(received.organization_vault, Some((org, vault)));
        assert!(!received.organization);
        received.merge(Changes {
            organization_vault: Some((org, uuid::Uuid::nil())),
            ..Changes::default()
        });
        assert!(received.organization);
        assert!(received.organization_vault.is_none());
    }
}
