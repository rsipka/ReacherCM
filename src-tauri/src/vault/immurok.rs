//! Linux companion API entries are exportable secrets. Use a fresh, reserved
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

#[cfg(not(target_os = "linux"))]
pub(crate) async fn request(_: Zeroizing<String>) -> Result<Zeroizing<String>, String> {
    Err(ERROR.into())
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
        .encode_slice(&*key, &mut *encoded)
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

pub async fn enable<F: std::future::Future<Output = Result<Zeroizing<String>, String>>>(
    manager: &tokio::sync::Mutex<super::manager::VaultManager>,
    send: impl Fn(Zeroizing<String>) -> F,
) -> Result<(), String> {
    let _guard = BUSY.try_lock().map_err(|_| ERROR)?;
    let (uuid, epoch) = {
        let vault = manager.lock().await;
        let (methods, _) = vault.unlock_enrolment().await.map_err(|e| e.to_string())?;
        if methods.has(KIND) {
            return Err(CHANGED.into());
        }
        (methods.user_uuid, vault.lock_epoch())
    };
    let name = format!(
        "{PREFIX}{}",
        &uuid::Uuid::new_v4().simple().to_string()[..20]
    );
    let cleanup =
        format!("Enrollment failed. If present, remove {name} in Immurok before retrying.");
    let key = provision(&name, send).await.map_err(|_| cleanup.clone())?;
    // Re-read after the device wait, preserving unrelated changes and refusing stale enrollment.
    let vault = manager.lock().await;
    let (mut methods, secret) = vault
        .unlock_enrolment()
        .await
        .map_err(|_| cleanup.clone())?;
    if vault.lock_epoch() != epoch || methods.user_uuid != uuid || methods.has(KIND) {
        return Err(cleanup);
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
        assert!(enable(mgr, send).await.is_err());
        assert!(device.borrow().is_empty());
        mgr.lock()
            .await
            .init_identity("recovery-password")
            .await
            .unwrap();
        enable(mgr, send).await.unwrap();
        assert!(enable(mgr, send).await.is_err());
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
        assert!(mgr.lock().await.unlock("recovery-password").await.unwrap());
        mgr.lock().await.remove_unlocker(&id).unwrap();
        assert!(mgr.lock().await.unlockers().is_none());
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
