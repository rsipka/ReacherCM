//! Companion API entries are exportable secrets. Use a fresh, reserved
//! entry per enrollment, never an SSH signature or the user's master password.
use super::biometric::{Seal, Unlockers};
use base64::{engine::general_purpose::STANDARD, Engine};
use zeroize::Zeroizing;

pub const KIND: &str = "immurok";
pub const PREFIX: &str = "RCM-Vault-";
pub const MARKER: &str = "RCM-vault-key-v1:";
const ERROR: &str = "Immurok unavailable or approval declined";
const CHANGED: &str = "Vault changed. Try again.";
static BUSY: tokio::sync::Mutex<()> = tokio::sync::Mutex::const_new(());

#[cfg(target_os = "linux")]
pub(crate) async fn request(command: Zeroizing<String>) -> Result<Zeroizing<String>, String> {
    use crate::immurok_socket::{exchange, socket};
    tokio::time::timeout(std::time::Duration::from_secs(40), async {
        let stream = tokio::net::UnixStream::connect(socket())
            .await
            .map_err(|_| ERROR)?;
        // Never deliver a new sealing key to a user-supplied socket listener.
        let uid = stream.peer_cred().map_err(|_| ERROR)?.uid();
        if uid != 0
            && !std::fs::read_to_string("/etc/passwd")
                .map_err(|_| ERROR)?
                .lines()
                .any(|line| {
                    line.starts_with("immurok:")
                        && line.split(':').nth(2).and_then(|v| v.parse::<u32>().ok()) == Some(uid)
                })
        {
            return Err(ERROR.to_owned());
        }
        exchange(stream, &command, 256).await
    })
    .await
    .map_err(|_| ERROR)?
}

#[cfg(any(target_os = "macos", windows))]
pub(crate) async fn request(command: Zeroizing<String>) -> Result<Zeroizing<String>, String> {
    use crate::immurok_cli;
    let label = command.strip_prefix("GET:api:").ok_or(ERROR)?;
    let mac = cfg!(target_os = "macos");
    let list = immurok_cli::request("LIST:api", 65536, 12)
        .await
        .map_err(|_| ERROR)?;
    let names = immurok_cli::names(&list, mac).map_err(|_| ERROR)?;
    if !names.iter().any(|name| name == label) {
        return Err(ERROR.into());
    }
    let reply = immurok_cli::request(&command, 256, if mac { 80 } else { 40 })
        .await
        .map_err(|_| ERROR)?;
    crate::immurok_socket::get_reply(reply, mac)
}

#[cfg(not(any(target_os = "linux", target_os = "macos", windows)))]
pub(crate) async fn request(_: Zeroizing<String>) -> Result<Zeroizing<String>, String> {
    Err(ERROR.into())
}

// BUSY permits one device operation. Scope replies to its unique ID so a
// delayed cancellation cannot dismiss the next attempt.
struct Pending {
    id: String,
    decision: tokio::sync::oneshot::Sender<bool>,
}

static PENDING: std::sync::Mutex<Option<Pending>> = std::sync::Mutex::new(None);

pub(crate) fn decide(id: &str, accept: bool) {
    let mut slot = PENDING.lock().unwrap();
    if slot.as_ref().is_some_and(|p| p.id == id) {
        if let Some(p) = slot.take() {
            let _ = p.decision.send(accept);
        }
    }
}

struct Attempt(String);

impl Drop for Attempt {
    fn drop(&mut self) {
        decide(&self.0, false);
    }
}

/// Drop the socket on cancellation. Even if a reply wins the race, only
/// release it after the lock screen confirms this attempt is still active.
pub(crate) async fn cancellable(
    request: impl std::future::Future<Output = Result<Zeroizing<String>, String>>,
    notify: impl Fn(&str, bool) -> Result<(), String>,
) -> Result<Zeroizing<String>, String> {
    let attempt = Attempt(uuid::Uuid::new_v4().to_string());
    let (decision, mut rx) = tokio::sync::oneshot::channel();
    *PENDING.lock().unwrap() = Some(Pending {
        id: attempt.0.clone(),
        decision,
    });
    notify(&attempt.0, false)?;
    let reply = tokio::select! {
        biased;
        _ = &mut rx => return Err(CHANGED.into()),
        result = request => result?,
    };
    if !reply.starts_with("OK:") {
        return Err(ERROR.into());
    }
    notify(&attempt.0, true)?;
    match tokio::time::timeout(std::time::Duration::from_secs(5), rx).await {
        Ok(Ok(true)) => Ok(reply),
        _ => Err(CHANGED.into()),
    }
}

async fn read<F: std::future::Future<Output = Result<Zeroizing<String>, String>>>(
    name: &str,
    send: impl Fn(Zeroizing<String>) -> F,
) -> Result<Zeroizing<[u8; 32]>, String> {
    // The local seal file is untrusted. Never turn its label into an arbitrary GET.
    if !name
        .strip_prefix(PREFIX)
        .is_some_and(|id| id.len() == 20 && id.bytes().all(|b| b.is_ascii_hexdigit()))
    {
        return Err(ERROR.into());
    }
    let reply = send(Zeroizing::new(format!("GET:api:{name}"))).await?;
    let encoded = reply
        .strip_prefix("OK:")
        .and_then(|v| v.strip_prefix(MARKER))
        .ok_or(ERROR)?;
    let mut key = Zeroizing::new([0u8; 32]);
    if STANDARD
        .decode_slice(encoded, &mut *key)
        .map_err(|_| ERROR)?
        != 32
    {
        return Err(ERROR.into());
    }
    Ok(key)
}

async fn provision<F: std::future::Future<Output = Result<Zeroizing<String>, String>>>(
    name: &str,
    send: impl Fn(Zeroizing<String>) -> F,
) -> Result<Zeroizing<[u8; 32]>, String> {
    use std::fmt::Write;
    let key = Zeroizing::new(rand::random::<[u8; 32]>());
    let mut encoded = Zeroizing::new([0u8; 44]);
    STANDARD
        .encode_slice(key.as_slice(), &mut *encoded)
        .map_err(|_| ERROR)?;
    // KEY:API_IMPORT appends a new slot. Never overwrite or delete by index.
    let mut label = [0u8; 32];
    label[..name.len()].copy_from_slice(name.as_bytes());
    let mut cmd = Zeroizing::new(String::with_capacity(256));
    cmd.push_str("KEY:API_IMPORT:");
    for byte in label.iter().chain(MARKER.as_bytes()).chain(encoded.iter()) {
        write!(cmd, "{byte:02x}").unwrap();
    }
    let reply = send(cmd).await?;
    reply
        .strip_prefix("OK:")
        .and_then(|v| v.parse::<u8>().ok())
        .ok_or(ERROR)?;
    if *read(name, &send).await? != *key {
        return Err(ERROR.into());
    }
    Ok(key)
}

// The macOS and Windows public CLI cannot import an API entry. Give the
// user one fresh value to transfer. Keep only a commitment in the backend,
// never accept a sealing key or a caller-selected entry from the webview.
struct Setup {
    label: String,
    uuid: String,
    epoch: u64,
    started: std::time::Instant,
    digest: [u8; 32],
    lifetime: tokio::sync::watch::Sender<()>,
}
static SETUP: std::sync::Mutex<Option<Setup>> = std::sync::Mutex::new(None);

fn new_label() -> String {
    format!(
        "{PREFIX}{}",
        &uuid::Uuid::new_v4().simple().to_string()[..20]
    )
}

pub(crate) async fn prepare(
    manager: &tokio::sync::Mutex<super::manager::VaultManager>,
) -> Result<(String, String), String> {
    use sha2::{Digest, Sha256};
    let _guard = BUSY.try_lock().map_err(|_| ERROR)?;
    let vault = manager.lock().await;
    let (methods, _) = vault.unlock_enrolment().await.map_err(|e| e.to_string())?;
    if methods.has(KIND) {
        return Err(CHANGED.into());
    }
    let key = Zeroizing::new(rand::random::<[u8; 32]>());
    let label = new_label();
    *SETUP.lock().unwrap() = Some(Setup {
        label: label.clone(),
        uuid: methods.user_uuid,
        epoch: vault.lock_epoch(),
        started: std::time::Instant::now(),
        lifetime: tokio::sync::watch::Sender::new(()),
        digest: Sha256::digest(key.as_slice()).into(),
    });
    let mut value = String::with_capacity(MARKER.len() + 44);
    value.push_str(MARKER);
    STANDARD.encode_string(key.as_slice(), &mut value);
    Ok((label, value))
}

/// Only the winner of the race with Verify can authorize cleanup. Use the
/// same lock order as enrollment and wait for any in-flight save to finish.
pub(crate) async fn cancel_setup(
    manager: &tokio::sync::Mutex<super::manager::VaultManager>,
    label: &str,
) -> bool {
    let vault = manager.lock().await;
    if SETUP
        .lock()
        .unwrap()
        .take_if(|s| s.label == label)
        .is_none()
    {
        return false;
    }
    !vault.unlockers().is_some_and(|methods| {
        methods
            .seals
            .iter()
            .any(|seal| seal.kind == KIND && seal.label == label)
    })
}

impl Setup {
    fn matches(&self, label: &str, uuid: &str, epoch: u64) -> bool {
        self.label == label
            && self.uuid == uuid
            && self.epoch == epoch
            && self.started.elapsed() < std::time::Duration::from_secs(300)
    }
}

pub async fn enable<F: std::future::Future<Output = Result<Zeroizing<String>, String>>>(
    manager: &tokio::sync::Mutex<super::manager::VaultManager>,
    manual: Option<String>,
    send: impl Fn(Zeroizing<String>) -> F,
) -> Result<(), String> {
    use sha2::{Digest, Sha256};
    let _guard = BUSY.try_lock().map_err(|_| ERROR)?;
    let (uuid, epoch) = {
        let vault = manager.lock().await;
        let (methods, _) = vault.unlock_enrolment().await.map_err(|e| e.to_string())?;
        if methods.has(KIND) {
            return Err(CHANGED.into());
        }
        (methods.user_uuid, vault.lock_epoch())
    };
    let name = manual.clone().unwrap_or_else(new_label);
    let cleanup = if manual.is_some() {
        // Manual cleanup guidance requires an acknowledged cancellation.
        "Enrollment failed. Check your unlock methods before retrying.".to_owned()
    } else {
        format!("Enrollment failed. If present, remove {name} in Immurok before retrying.")
    };
    let key = if manual.is_some() {
        let (digest, mut lifetime) = SETUP
            .lock()
            .unwrap()
            .as_ref()
            .filter(|s| s.matches(&name, &uuid, epoch))
            .map(|s| (s.digest, s.lifetime.subscribe()))
            .ok_or(CHANGED)?;
        let key = tokio::select! {
            biased;
            _ = lifetime.changed() => return Err(CHANGED.into()),
            result = read(&name, send) => result?,
        };
        if <[u8; 32]>::from(Sha256::digest(key.as_slice())) != digest {
            return Err(ERROR.into());
        }
        key
    } else {
        provision(&name, send).await.map_err(|_| cleanup.clone())?
    };
    // Re-read after the device wait, preserving unrelated changes and refusing stale enrollment.
    let vault = manager.lock().await;
    let (mut methods, secret) = vault
        .unlock_enrolment()
        .await
        .map_err(|_| cleanup.clone())?;
    if vault.lock_epoch() != epoch || methods.user_uuid != uuid || methods.has(KIND) {
        return Err(cleanup);
    }
    if manual.is_some() {
        let mut pending = SETUP.lock().unwrap();
        if !pending
            .as_ref()
            .is_some_and(|s| s.matches(&name, &uuid, epoch))
        {
            return Err(CHANGED.into());
        }
        pending.take();
    }
    let seal = methods
        .seal_with(&key, KIND, &name, &secret[..])
        .map_err(|_| cleanup.clone())?;
    methods.add(seal);
    vault.save_unlockers(&methods).map_err(|_| cleanup)
}

fn enrolled(methods: &Unlockers) -> Result<&Seal, String> {
    methods
        .seals
        .iter()
        .find(|s| s.kind == KIND)
        .ok_or_else(|| CHANGED.into())
}

pub async fn unlock<F: std::future::Future<Output = Result<Zeroizing<String>, String>>>(
    manager: &tokio::sync::Mutex<super::manager::VaultManager>,
    send: impl Fn(Zeroizing<String>) -> F,
) -> Result<bool, String> {
    let _guard = BUSY.try_lock().map_err(|_| ERROR)?;
    let (methods, epoch) = {
        let vault = manager.lock().await;
        if !vault.is_locked() {
            return Err(CHANGED.into());
        }
        (vault.unlockers().ok_or(CHANGED)?, vault.lock_epoch())
    };
    let seal = enrolled(&methods)?;
    let key = read(&seal.label, send).await?;
    let mut vault = manager.lock().await;
    let current = vault.unlockers().ok_or(CHANGED)?;
    let active = enrolled(&current)?;
    if !vault.is_locked()
        || vault.lock_epoch() != epoch
        || current.user_uuid != methods.user_uuid
        || active.id != seal.id
        || active.label != seal.label
    {
        return Err(CHANGED.into());
    }
    let secret = current.open_with(&key, active).map_err(|_| ERROR)?;
    vault
        .unlock_with_device(&secret)
        .await
        .map_err(|e| e.to_string())
}

#[cfg(test)]
mod tests {
    use super::*;
    #[cfg(target_os = "linux")]
    #[tokio::test]
    async fn switch_to_password_disconnects_silent_companion_and_rejects_late_replies() {
        use tokio::io::AsyncReadExt;
        let (client, mut server) = tokio::net::UnixStream::pair().unwrap();
        let id = std::cell::RefCell::new(String::new());
        let waiting = cancellable(
            crate::immurok_socket::exchange(client, "GET:api:example", 256),
            |attempt, ready| {
                assert!(!ready);
                *id.borrow_mut() = attempt.into();
                Ok(())
            },
        );
        let switch = async {
            let mut line = [0; 16];
            server.read_exact(&mut line).await.unwrap();
            assert_eq!(&line, b"GET:api:example\n");
            decide(&id.borrow(), false);
            assert_eq!(server.read(&mut line).await.unwrap(), 0);
        };
        tokio::time::timeout(std::time::Duration::from_secs(2), async {
            let (result, ()) = tokio::join!(waiting, switch);
            assert!(result.is_err());
        })
        .await
        .unwrap();
        // A reply already buffered when the user switches still needs a
        // positive response from the same screen. A retry gets a fresh ID.
        for accept in [false, true] {
            let result = cancellable(
                async { Ok(Zeroizing::new("OK:example".into())) },
                |attempt, ready| {
                    assert_ne!(attempt, *id.borrow());
                    decide(&id.borrow(), true);
                    if ready {
                        decide(attempt, accept);
                    }
                    Ok(())
                },
            )
            .await;
            assert_eq!(result.is_ok(), accept);
        }
        assert!(PENDING.lock().unwrap().is_none());
    }

    const NAME: &str = "RCM-Vault-0123456789abcdef0123";

    #[tokio::test]
    async fn append_verify_reload_and_remove_without_storing_the_key() {
        let device = &std::cell::RefCell::new(String::new());
        let label = &std::cell::RefCell::new(String::new());
        let send = |cmd: Zeroizing<String>| async move {
            if let Some(hex) = cmd.strip_prefix("KEY:API_IMPORT:") {
                assert!(device.borrow().is_empty());
                let bytes: Vec<_> = (0..hex.len())
                    .step_by(2)
                    .map(|i| u8::from_str_radix(&hex[i..i + 2], 16).unwrap())
                    .collect();
                *label.borrow_mut() = String::from_utf8(bytes[..30].to_vec()).unwrap();
                assert_eq!(&bytes[30..32], &[0, 0]);
                *device.borrow_mut() = String::from_utf8(bytes[32..].to_vec()).unwrap();
                Ok(Zeroizing::new("OK:3".into()))
            } else {
                assert_eq!(*cmd, format!("GET:api:{}", label.borrow()));
                Ok(Zeroizing::new(format!("OK:{}", device.borrow())))
            }
        };
        let dir = tempfile::tempdir().unwrap();
        let mgr =
            &tokio::sync::Mutex::new(crate::vault::manager::VaultManager::new(dir.path().into()));
        assert!(enable(mgr, None, send).await.is_err());
        assert!(device.borrow().is_empty());
        let recovery_password = uuid::Uuid::new_v4().to_string();
        mgr.lock()
            .await
            .init_identity(&recovery_password)
            .await
            .unwrap();
        enable(mgr, None, send).await.unwrap();
        assert!(enable(mgr, None, send).await.is_err());
        let methods = mgr.lock().await.unlockers().unwrap();
        let id = enrolled(&methods).unwrap().id.clone();
        let json = serde_json::to_string(&methods).unwrap();
        assert!(!json.contains(device.borrow().strip_prefix(MARKER).unwrap()));
        mgr.lock().await.hold();
        assert!(!mgr.lock().await.auto_unlock().await.unwrap());
        assert!(unlock(mgr, |cmd| async move {
            mgr.lock().await.hold();
            send(cmd).await
        })
        .await
        .is_err());
        assert!(mgr.lock().await.is_locked());
        assert!(unlock(mgr, send).await.unwrap());
        mgr.lock().await.hold();
        *device.borrow_mut() = format!("{MARKER}{}", STANDARD.encode([7; 32]));
        assert!(unlock(mgr, send).await.is_err());
        assert!(mgr.lock().await.is_locked());
        assert!(mgr.lock().await.unlock(&recovery_password).await.unwrap());
        mgr.lock().await.remove_unlocker(&id).unwrap();
        assert!(mgr.lock().await.unlockers().is_none());

        // Manual setup must read back the generated key from the exact entry.
        let (expired, _) = prepare(mgr).await.unwrap();
        SETUP.lock().unwrap().as_mut().unwrap().started -= std::time::Duration::from_secs(301);
        assert!(enable(mgr, Some(expired), send).await.is_err());
        let (stale, _) = prepare(mgr).await.unwrap();
        mgr.lock().await.hold();
        mgr.lock().await.unlock(&recovery_password).await.unwrap();
        assert!(enable(mgr, Some(stale), send).await.is_err());
        let (old, _) = prepare(mgr).await.unwrap();
        let (name, value) = prepare(mgr).await.unwrap();
        assert!(!cancel_setup(mgr, &old).await);
        assert!(enable(mgr, Some(old), send).await.is_err());
        *label.borrow_mut() = name.clone();
        assert!(enable(mgr, Some(name.clone()), send).await.is_err());
        assert!(mgr.lock().await.unlockers().is_none());
        *device.borrow_mut() = value;
        let silent = enable(mgr, Some(name.clone()), |_| async {
            assert!(cancel_setup(mgr, &name).await);
            assert!(!cancel_setup(mgr, &name).await);
            std::future::pending().await
        });
        assert!(
            tokio::time::timeout(std::time::Duration::from_secs(1), silent)
                .await
                .unwrap()
                .is_err()
        );
        assert!(enable(mgr, Some(name), send).await.is_err());
        let (name, value) = prepare(mgr).await.unwrap();
        *label.borrow_mut() = name.clone();
        *device.borrow_mut() = value;
        enable(mgr, Some(name.clone()), send).await.unwrap();
        // A late Cancel (including teardown) must not advise deleting the active key.
        assert!(!cancel_setup(mgr, &name).await);
        mgr.lock().await.hold();
        assert!(unlock(mgr, send).await.unwrap());
    }

    #[tokio::test]
    async fn fail_closed_on_denial_bad_names_wrong_or_missing_readback() {
        for name in ["login", "RCM-Vault-0123456789abcdef012\n"] {
            assert!(read(name, |_| async { panic!("unexpected GET") })
                .await
                .is_err());
        }
        for response in [
            "ERROR:DENIED",
            "OK:",
            "OK:RCM-vault-key-v1:abc",
            "OK:RCM-vault-key-v1:AAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAA=",
        ] {
            let send = |cmd: Zeroizing<String>| async move {
                Ok(Zeroizing::new(if cmd.starts_with("KEY:") {
                    "OK:0".to_owned()
                } else {
                    response.to_owned()
                }))
            };
            assert!(provision(NAME, send).await.is_err());
        }
        assert!(provision(NAME, |cmd: Zeroizing<String>| async move {
            assert!(cmd.starts_with("KEY:"));
            Ok(Zeroizing::new("ERROR:FULL".into()))
        })
        .await
        .is_err());
    }
}
