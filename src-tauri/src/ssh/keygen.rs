//! Making new SSH key pairs.
//!
//! The randomness is the operating system's, taken directly: `getrandom`
//! (`getrandom(2)` on Linux and Android, `getentropy` / CommonCrypto on macOS
//! and iOS, `ProcessPrng` on Windows), the same sources `ssh-keygen` reads.
//! Reacher CM adds no generator, seed or mixing of its own, and never falls
//! back to anything weaker: if the system cannot give randomness, no key is
//! made.
//!
//! - Ed25519: the private key is a 32-byte seed straight from the OS, 256
//!   bits of entropy for a key of about 128-bit strength.
//! - ECDSA P-384: the secret scalar is drawn from the same source (rejection
//!   sampled to the curve order), about 192-bit strength. For systems that
//!   only accept NIST curves (FIPS mode).
//! - ECDSA P-521: the same, on the largest NIST curve, about 256-bit strength.
//! - RSA: `rsa` draws its prime candidates from the same source; 4096 bits,
//!   e = 65537, about 140-bit strength.
//!
//! Every new key is checked before it is handed out: it must sign and verify
//! a message, and an RSA modulus must be exactly the size asked for. The
//! caller also refuses a key whose fingerprint it already holds, which a
//! working source never produces.

use russh::keys::ssh_key::{
    rand_core::{TryCryptoRng, TryRng, UnwrapErr},
    Algorithm, EcdsaCurve, HashAlg, LineEnding, PrivateKey,
};
use serde::{Deserialize, Serialize};
use zeroize::Zeroizing;

/// The kinds of key offered. Deliberately short: no DSA (broken); of the
/// ECDSA curves only P-384 and P-521, for systems that require NIST curves.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "lowercase")]
pub enum KeyKind {
    Ed25519,
    #[serde(rename = "p384")]
    EcdsaP384,
    #[serde(rename = "p521")]
    EcdsaP521,
    Rsa4096,
}

impl KeyKind {
    fn algorithm(self) -> Algorithm {
        match self {
            KeyKind::Ed25519 => Algorithm::Ed25519,
            KeyKind::EcdsaP384 => Algorithm::Ecdsa { curve: EcdsaCurve::NistP384 },
            KeyKind::EcdsaP521 => Algorithm::Ecdsa { curve: EcdsaCurve::NistP521 },
            KeyKind::Rsa4096 => Algorithm::Rsa { hash: None },
        }
    }
}

/// A freshly made key: the private half in OpenSSH format (encrypted when a
/// passphrase was given) and what a person needs to recognise it.
pub struct GeneratedKey {
    pub private_openssh: Zeroizing<String>,
    pub public_openssh: String,
    pub fingerprint: String,
    pub algo: String,
}

/// The OS generator. A struct rather than `getrandom::SysRng` named at each
/// use, so a test can count that this, and nothing else, was read.
pub(crate) fn os_rng() -> rand::rngs::SysRng {
    rand::rngs::SysRng
}

/// Ask the OS for randomness once before generating, so an unavailable
/// source is a plain error rather than a panic halfway through a key.
fn preflight<R: TryRng>(rng: &mut R) -> Result<(), String> {
    let mut probe = Zeroizing::new([0u8; 32]);
    rng.try_fill_bytes(probe.as_mut())
        .map_err(|_| "This system did not provide secure randomness, so no key was made.".to_string())?;
    // All zeros from a working source has probability 2^-256: it means the
    // source is broken, not that we were unlucky.
    if probe.iter().all(|b| *b == 0) {
        return Err("This system's random source returned no randomness, so no key was made.".into());
    }
    Ok(())
}

/// Make a key pair with `rng`. Public for tests, which pass a counting
/// wrapper; everything else calls [`generate`].
pub(crate) fn generate_with<R: TryCryptoRng + Clone>(
    rng: R,
    kind: KeyKind,
    comment: &str,
    passphrase: Option<&str>,
) -> Result<GeneratedKey, String> {
    let mut probe = rng.clone();
    preflight(&mut probe)?;

    // `PrivateKey::random` wants an infallible generator. A source that
    // worked a moment ago does not fail in practice, but if it does the
    // panic is caught here and becomes an error: never a key made from
    // whatever happened to be there.
    let algorithm = kind.algorithm();
    let mut infallible = UnwrapErr(rng.clone());
    let made = std::panic::catch_unwind(std::panic::AssertUnwindSafe(|| PrivateKey::random(&mut infallible, algorithm)));
    let mut key = match made {
        Ok(Ok(key)) => key,
        Ok(Err(e)) => return Err(format!("Could not make the key: {e}")),
        Err(_) => return Err("The system's random source failed while the key was being made, so no key was made.".into()),
    };
    let comment = comment.trim();
    if !comment.is_empty() {
        key.set_comment(comment);
    }

    self_test(&key, kind)?;

    let public_openssh = key.public_key().to_openssh().map_err(|e| e.to_string())?;
    let fingerprint = key.fingerprint(HashAlg::Sha256).to_string();
    let algo = key.algorithm().as_str().to_string();

    let stored = match passphrase.filter(|p| !p.is_empty()) {
        Some(pass) => {
            let mut salt_rng = rng;
            key.encrypt(&mut salt_rng, pass).map_err(|e| format!("Could not encrypt the key: {e}"))?
        }
        None => key,
    };
    let private_openssh = stored.to_openssh(LineEnding::LF).map_err(|e| e.to_string())?;

    Ok(GeneratedKey { private_openssh, public_openssh, fingerprint, algo })
}

/// Make a key pair from the operating system's random source.
pub fn generate(kind: KeyKind, comment: &str, passphrase: Option<&str>) -> Result<GeneratedKey, String> {
    generate_with(os_rng(), kind, comment, passphrase)
}

/// A new key must sign, its signature must verify, and an RSA key must be
/// the size asked for. Cheap, and it catches a broken build of the crypto
/// before a key that cannot log in is pushed to a hundred servers.
fn self_test(key: &PrivateKey, kind: KeyKind) -> Result<(), String> {
    const NAMESPACE: &str = "reachercm-keygen-selftest";
    let msg = b"reacher cm key self-test";
    let sig = key
        .sign(NAMESPACE, HashAlg::Sha512, msg)
        .map_err(|e| format!("The new key failed its self-test: {e}"))?;
    key.public_key()
        .verify(NAMESPACE, msg, &sig)
        .map_err(|e| format!("The new key failed its self-test: {e}"))?;
    if kind == KeyKind::Rsa4096 {
        let bits = key.key_data().rsa().map(|k| k.key_size()).unwrap_or(0);
        if bits != 4096 {
            return Err(format!("The new RSA key has {bits} bits instead of 4096."));
        }
    }
    if key.algorithm() != kind.algorithm() && kind != KeyKind::Rsa4096 {
        return Err("The new key is not of the kind asked for.".into());
    }
    Ok(())
}

#[cfg(test)]
#[path = "keygen_tests.rs"]
mod tests;
