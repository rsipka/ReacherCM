//! Whether a private key needs a passphrase, and whether one opens it:
//! for "Unlock credential keys at start" (the web app asks for the
//! passphrases of the saved credentials' keys right after unlock).

use wasm_bindgen::prelude::*;

/// The key text with Windows line ends and a byte order mark taken off.
fn normalize(material: &str) -> String {
    material.trim_start_matches('\u{feff}').replace("\r\n", "\n").trim().to_string() + "\n"
}

/// Whether the key is passphrase-protected (None: not a key we can read),
/// as the app tells: OpenSSH says so itself, PuTTY in its header, PEM by
/// "ENCRYPTED".
fn encrypted(text: &str) -> Option<bool> {
    if let Ok(key) = russh::keys::ssh_key::PrivateKey::from_openssh(text) {
        return Some(key.is_encrypted());
    }
    if text.starts_with("PuTTY-User-Key-File-") {
        return text.lines().find_map(|l| l.strip_prefix("Encryption:")).map(|v| v.trim() != "none");
    }
    if text.starts_with("-----BEGIN ") {
        return Some(text.contains("ENCRYPTED"));
    }
    None
}

/// "plain" (no passphrase needed), "open" (`passphrase` opens it), "locked"
/// (it needs one and this is not it, or none was given) or "unreadable".
pub fn key_state(key: &str, passphrase: Option<&str>) -> &'static str {
    let text = normalize(key);
    match encrypted(&text) {
        None => "unreadable",
        Some(false) => "plain",
        Some(true) => match passphrase.filter(|p| !p.is_empty()) {
            None => "locked",
            Some(pass) => match russh::keys::decode_secret_key(&text, Some(pass)) {
                Ok(k) if !k.is_encrypted() => "open",
                _ => "locked",
            },
        },
    }
}

/// See [`key_state`].
#[wasm_bindgen(js_name = keyState)]
pub fn key_state_js(key: String, passphrase: Option<String>) -> String {
    key_state(&key, passphrase.as_deref()).to_string()
}

#[cfg(test)]
mod tests {
    use super::key_state;
    use russh::keys::ssh_key::{LineEnding, PrivateKey};

    #[test]
    fn tells_plain_locked_and_open_keys_apart() {
        let key = PrivateKey::from(russh::keys::ssh_key::private::Ed25519Keypair::from_seed(&[7; 32]));
        let plain = key.to_openssh(LineEnding::LF).unwrap().to_string();
        assert_eq!(key_state(&plain, None), "plain");
        let locked = key.encrypt(&mut rand::rng(), "secret phrase").unwrap().to_openssh(LineEnding::CRLF).unwrap().to_string();
        assert_eq!(key_state(&locked, None), "locked");
        assert_eq!(key_state(&locked, Some("")), "locked");
        assert_eq!(key_state(&locked, Some("wrong")), "locked");
        assert_eq!(key_state(&locked, Some("secret phrase")), "open");
        assert_eq!(key_state("not a key", None), "unreadable");
    }
}
