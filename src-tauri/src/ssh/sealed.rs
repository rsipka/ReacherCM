//! SSH keys that only some of your devices can open.
//!
//! Every device of one person shares the same vault identity, so a key in
//! the synced vault is a key on every device. For "selected devices" each
//! device has a key pair of its own (X25519, the private half in the
//! device-only vault, never synced) and publishes the public half in the
//! synced vault. Those records sit inside the end-to-end encrypted vault, so
//! only the person's own devices can write them: no server can slip in a
//! device of its own.
//!
//! A sealed key is encrypted once, with a fresh random content key
//! (XChaCha20-Poly1305), and that content key is wrapped for each chosen
//! device: an ephemeral X25519 exchange with the device's public key, HKDF-
//! SHA256 over the shared secret and both public keys, and XChaCha20-
//! Poly1305 again. The sync backend and every other device hold only
//! ciphertext. Changing the device list seals the key again with a new
//! content key.

use base64::{engine::general_purpose::STANDARD as B64, Engine};
use chacha20poly1305::{
    aead::{Aead, KeyInit, Payload},
    XChaCha20Poly1305, XNonce,
};
use hkdf::Hkdf;
use serde::{Deserialize, Serialize};
use sha2::Sha256;
use x25519_dalek::{PublicKey, StaticSecret};
use zeroize::Zeroizing;

const WRAP_INFO: &[u8] = b"reachercm sealed ssh key v1";

/// `n` bytes from the operating system's random source, or an error.
fn os_bytes<const N: usize>() -> Result<Zeroizing<[u8; N]>, String> {
    use russh::keys::ssh_key::rand_core::TryRng;
    let mut out = Zeroizing::new([0u8; N]);
    crate::ssh::keygen::os_rng()
        .try_fill_bytes(out.as_mut())
        .map_err(|_| "This system did not provide secure randomness.".to_string())?;
    Ok(out)
}

/// A device's own key pair. The secret never leaves the device-only vault.
#[derive(Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct DeviceSecret {
    pub device_id: String,
    /// Base64 of the 32-byte X25519 secret.
    pub secret: String,
}

impl DeviceSecret {
    pub fn generate(device_id: &str) -> Result<Self, String> {
        let bytes = os_bytes::<32>()?;
        Ok(Self { device_id: device_id.to_string(), secret: B64.encode(bytes.as_ref()) })
    }

    fn secret(&self) -> Result<StaticSecret, String> {
        let raw = Zeroizing::new(B64.decode(&self.secret).map_err(|_| "This device's key is damaged.")?);
        let arr: [u8; 32] = raw.as_slice().try_into().map_err(|_| "This device's key is damaged.")?;
        Ok(StaticSecret::from(arr))
    }

    /// Base64 of the public half, as published in the synced vault.
    pub fn public(&self) -> Result<String, String> {
        Ok(B64.encode(PublicKey::from(&self.secret()?).as_bytes()))
    }
}

/// A device as every device sees it: kept in the synced vault.
#[derive(Debug, Clone, Serialize, Deserialize, PartialEq)]
#[serde(rename_all = "camelCase")]
pub struct DeviceRecord {
    pub device_id: String,
    pub label: String,
    pub platform: String,
    /// Base64 X25519 public key.
    pub public_key: String,
    pub updated_at: i64,
}

/// The content key wrapped for one device.
#[derive(Debug, Clone, Serialize, Deserialize, PartialEq)]
#[serde(rename_all = "camelCase")]
pub struct Wrap {
    pub device_id: String,
    /// The device public key this wrap was made for, so a device whose key
    /// changed knows its old wrap is not for it.
    pub device_public: String,
    pub ephemeral: String,
    pub nonce: String,
    pub wrapped: String,
}

/// A key sealed for some devices. The private material is in `ciphertext`;
/// everything else is what a list shows, readable on every device.
#[derive(Debug, Clone, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct SealedKey {
    pub nonce: String,
    pub ciphertext: String,
    pub wraps: Vec<Wrap>,
    pub algo: Option<String>,
    pub fingerprint: Option<String>,
    pub public_key: Option<String>,
    pub encrypted: bool,
    pub has_passphrase: bool,
    pub origin: Option<String>,
}

fn decode<const N: usize>(text: &str, what: &str) -> Result<[u8; N], String> {
    B64.decode(text)
        .ok()
        .and_then(|v| <[u8; N]>::try_from(v.as_slice()).ok())
        .ok_or_else(|| format!("The sealed key's {what} is damaged."))
}

fn wrap_key(shared: &[u8; 32], eph: &[u8; 32], device: &[u8; 32]) -> Result<Zeroizing<[u8; 32]>, String> {
    let mut salt = [0u8; 64];
    salt[..32].copy_from_slice(eph);
    salt[32..].copy_from_slice(device);
    let hk = Hkdf::<Sha256>::new(Some(&salt), shared);
    let mut out = Zeroizing::new([0u8; 32]);
    hk.expand(WRAP_INFO, out.as_mut()).map_err(|_| "Key derivation failed.".to_string())?;
    Ok(out)
}

/// The associated data binding a wrap to its key and device, so a wrap
/// cannot be moved to another key or another device's slot.
fn wrap_aad(key_id: &str, device_id: &str) -> Vec<u8> {
    format!("{key_id}\n{device_id}").into_bytes()
}

/// Seal `plaintext` (a `StoredKeyMaterial` as JSON) for `devices`.
pub fn seal(key_id: &str, plaintext: &[u8], devices: &[DeviceRecord]) -> Result<(String, String, Vec<Wrap>), String> {
    if devices.is_empty() {
        return Err("Choose at least one device.".into());
    }
    let content = os_bytes::<32>()?;
    let nonce = os_bytes::<24>()?;
    let cipher = XChaCha20Poly1305::new((&*content).into());
    let ciphertext = cipher
        .encrypt(&XNonce::from(*nonce), Payload { msg: plaintext, aad: key_id.as_bytes() })
        .map_err(|_| "Could not encrypt the key.".to_string())?;
    let mut wraps = Vec::with_capacity(devices.len());
    for device in devices {
        let device_pk = PublicKey::from(decode::<32>(&device.public_key, "device key")?);
        let eph_secret = StaticSecret::from(*os_bytes::<32>()?);
        let eph_public = PublicKey::from(&eph_secret);
        let shared = Zeroizing::new(*eph_secret.diffie_hellman(&device_pk).as_bytes());
        if shared.iter().all(|b| *b == 0) {
            return Err(format!("The key of device {} is not usable.", device.label));
        }
        let kek = wrap_key(&shared, eph_public.as_bytes(), device_pk.as_bytes())?;
        let wnonce = os_bytes::<24>()?;
        let wrapped = XChaCha20Poly1305::new((&*kek).into())
            .encrypt(
                &XNonce::from(*wnonce),
                Payload { msg: content.as_ref(), aad: &wrap_aad(key_id, &device.device_id) },
            )
            .map_err(|_| "Could not wrap the key.".to_string())?;
        wraps.push(Wrap {
            device_id: device.device_id.clone(),
            device_public: device.public_key.clone(),
            ephemeral: B64.encode(eph_public.as_bytes()),
            nonce: B64.encode(wnonce.as_ref()),
            wrapped: B64.encode(wrapped),
        });
    }
    Ok((B64.encode(nonce.as_ref()), B64.encode(ciphertext), wraps))
}

/// Open a sealed key with this device's secret. `Ok(None)` when the key was
/// not sealed for this device (or for this device's current key).
pub fn open(key_id: &str, sealed: &SealedKey, me: &DeviceSecret) -> Result<Option<Zeroizing<Vec<u8>>>, String> {
    let my_public = me.public()?;
    let Some(wrap) = sealed.wraps.iter().find(|w| w.device_id == me.device_id && w.device_public == my_public) else {
        return Ok(None);
    };
    let secret = me.secret()?;
    let eph = PublicKey::from(decode::<32>(&wrap.ephemeral, "wrap")?);
    let shared = Zeroizing::new(*secret.diffie_hellman(&eph).as_bytes());
    let device_pk = PublicKey::from(&secret);
    let kek = wrap_key(&shared, eph.as_bytes(), device_pk.as_bytes())?;
    let wnonce = decode::<24>(&wrap.nonce, "wrap")?;
    let wrapped = B64.decode(&wrap.wrapped).map_err(|_| "The sealed key's wrap is damaged.")?;
    let content = Zeroizing::new(
        XChaCha20Poly1305::new((&*kek).into())
            .decrypt(&XNonce::from(wnonce), Payload { msg: &wrapped, aad: &wrap_aad(key_id, &me.device_id) })
            .map_err(|_| "This device could not open the key.".to_string())?,
    );
    let content: [u8; 32] = content.as_slice().try_into().map_err(|_| "The sealed key is damaged.")?;
    let content = Zeroizing::new(content);
    let nonce = decode::<24>(&sealed.nonce, "nonce")?;
    let ciphertext = B64.decode(&sealed.ciphertext).map_err(|_| "The sealed key is damaged.")?;
    let plain = XChaCha20Poly1305::new((&*content).into())
        .decrypt(&XNonce::from(nonce), Payload { msg: &ciphertext, aad: key_id.as_bytes() })
        .map_err(|_| "The sealed key is damaged.".to_string())?;
    Ok(Some(Zeroizing::new(plain)))
}

#[cfg(test)]
#[path = "sealed_tests.rs"]
mod tests;
