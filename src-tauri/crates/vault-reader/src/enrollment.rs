//! The receiving side of the app's device approval ("Approve this device"
//! on a trusted device), so a browser gets the account's vault identity the
//! same way a new phone does. The Sync server only relays: it sees the two
//! one-time public keys and ciphertext. Both people compare a 6-digit code.
//!
//! Mirrors `src-tauri/src/ipc/sync_vault_enrollment.rs`:
//! 1. `start`: send a commitment to this side's one-time key.
//! 2. The trusted device claims the request and sends its one-time key.
//! 3. `reveal`: send this side's key; both now show the same code.
//! 4. The trusted device sends the identity sealed under the transfer key.

use base64::{engine::general_purpose::URL_SAFE_NO_PAD as BASE64, Engine};
use chacha20poly1305::{
    aead::{Aead, KeyInit},
    XChaCha20Poly1305, XNonce,
};
use sha2::{Digest, Sha256};
use x25519_dalek::{PublicKey, StaticSecret};
use zeroize::Zeroizing;

use crate::{Error, Result};

const MAX_PAYLOAD: usize = 64 * 1024;

fn bad(m: &str) -> Error {
    Error::Format(format!("device approval: {m}"))
}

/// One approval request, from the side that receives the identity.
pub struct Recipient {
    secret: StaticSecret,
}

impl Default for Recipient {
    fn default() -> Self {
        Self::new()
    }
}

impl Recipient {
    pub fn new() -> Self {
        let mut bytes = Zeroizing::new([0u8; 32]);
        getrandom::fill(bytes.as_mut()).expect("the system has random numbers");
        Self {
            secret: StaticSecret::from(*bytes),
        }
    }

    #[doc(hidden)]
    pub fn from_secret(secret: [u8; 32]) -> Self {
        Self {
            secret: StaticSecret::from(secret),
        }
    }

    /// This side's one-time public key (URL-safe base64, as the server relays it).
    pub fn public_key(&self) -> String {
        BASE64.encode(PublicKey::from(&self.secret).as_bytes())
    }

    /// What `start` sends before the key itself.
    pub fn commitment(&self) -> String {
        commitment(&PublicKey::from(&self.secret))
    }

    /// The 6-digit code both devices show, once the trusted device's key is in.
    /// `server` is the account's server as the app writes it (`https://host/`).
    pub fn code(&self, id: &str, server: &str, username: &str, sender_key: &str) -> Result<String> {
        Ok(self.keys(id, server, username, sender_key)?.0)
    }

    /// Open what the trusted device delivered: the account's device transfer (JSON).
    pub fn open(
        &self,
        id: &str,
        server: &str,
        username: &str,
        sender_key: &str,
        ciphertext: &str,
    ) -> Result<Zeroizing<Vec<u8>>> {
        let (_, key) = self.keys(id, server, username, sender_key)?;
        let sealed = BASE64.decode(ciphertext.trim()).map_err(|_| bad("payload"))?;
        if !(40..=MAX_PAYLOAD).contains(&sealed.len()) {
            return Err(bad("payload"));
        }
        let (nonce, body) = sealed.split_at(24);
        let nonce: [u8; 24] = nonce.try_into().expect("split at 24");
        XChaCha20Poly1305::new((&*key).into())
            .decrypt(&XNonce::from(nonce), body)
            .map(Zeroizing::new)
            .map_err(|_| Error::Decrypt("device approval".into()))
    }

    fn keys(
        &self,
        id: &str,
        server: &str,
        username: &str,
        sender_key: &str,
    ) -> Result<(String, Zeroizing<[u8; 32]>)> {
        let sender: [u8; 32] = BASE64
            .decode(sender_key.trim())
            .ok()
            .and_then(|k| k.try_into().ok())
            .ok_or_else(|| bad("key"))?;
        let sender = PublicKey::from(sender);
        let recipient = PublicKey::from(&self.secret);
        let shared = self.secret.diffie_hellman(&sender);
        if !shared.was_contributory() {
            return Err(bad("key"));
        }
        let mut transcript = Sha256::new();
        transcript.update(b"reachercm-vault-enrollment-v1");
        for value in [
            id.as_bytes(),
            server.as_bytes(),
            username.as_bytes(),
            recipient.as_bytes(),
            sender.as_bytes(),
        ] {
            transcript.update((value.len() as u64).to_be_bytes());
            transcript.update(value);
        }
        let derivation = hkdf::Hkdf::<Sha256>::new(Some(&transcript.finalize()), shared.as_bytes());
        let mut code = Zeroizing::new([0u8; 4]);
        let mut key = Zeroizing::new([0u8; 32]);
        derivation.expand(b"comparison", code.as_mut()).map_err(|_| bad("code"))?;
        derivation.expand(b"transfer", key.as_mut()).map_err(|_| bad("key"))?;
        Ok((format!("{:06}", u32::from_be_bytes(*code) % 1_000_000), key))
    }
}

/// The commitment `start` sends: SHA-256 over a label and the public key.
pub fn commitment(key: &PublicKey) -> String {
    let mut digest = Sha256::new();
    digest.update(b"reachercm-vault-enrollment-commitment-v1");
    digest.update(key.as_bytes());
    BASE64.encode(digest.finalize())
}
