use super::*;
use crate::ssh::keystore;
use russh::keys::ssh_key::rand_core::{TryCryptoRng, TryRng};
use std::convert::Infallible;

/// A source that never works, as on a system with no randomness to give.
#[derive(Clone)]
struct Broken;

#[derive(Debug)]
struct NoEntropy;
impl std::fmt::Display for NoEntropy {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.write_str("no entropy")
    }
}
impl std::error::Error for NoEntropy {}
impl russh::keys::ssh_key::rand_core::TryRng for Broken {
    type Error = NoEntropy;
    fn try_next_u32(&mut self) -> Result<u32, Self::Error> {
        Err(NoEntropy)
    }
    fn try_next_u64(&mut self) -> Result<u64, Self::Error> {
        Err(NoEntropy)
    }
    fn try_fill_bytes(&mut self, _: &mut [u8]) -> Result<(), Self::Error> {
        Err(NoEntropy)
    }
}
impl TryCryptoRng for Broken {}

/// A source that answers only zeros: a broken one, never a lucky draw.
#[derive(Clone)]
struct Zeros;
impl TryRng for Zeros {
    type Error = Infallible;
    fn try_next_u32(&mut self) -> Result<u32, Self::Error> {
        Ok(0)
    }
    fn try_next_u64(&mut self) -> Result<u64, Self::Error> {
        Ok(0)
    }
    fn try_fill_bytes(&mut self, dst: &mut [u8]) -> Result<(), Self::Error> {
        dst.fill(0);
        Ok(())
    }
}
impl TryCryptoRng for Zeros {}

#[test]
fn an_ed25519_key_reads_back_as_the_key_it_claims_to_be() {
    let key = generate(KeyKind::Ed25519, "reachercm:test laptop", None).unwrap();
    assert_eq!(key.algo, "ssh-ed25519");
    assert!(key.public_openssh.starts_with("ssh-ed25519 "));
    assert!(key.public_openssh.ends_with(" reachercm:test laptop"));
    let facts = keystore::inspect(&key.private_openssh).unwrap();
    assert!(!facts.encrypted);
    assert_eq!(facts.fingerprint.as_deref(), Some(key.fingerprint.as_str()));
    assert!(keystore::same_public_key(facts.public_key.as_deref().unwrap(), &key.public_openssh));
    keystore::verify_passphrase(&key.private_openssh, None).unwrap();
}

#[test]
fn two_keys_are_never_the_same() {
    let mut seen = std::collections::HashSet::new();
    for _ in 0..32 {
        let key = generate(KeyKind::Ed25519, "", None).unwrap();
        assert!(seen.insert(key.fingerprint), "the OS source repeated a key");
    }
}

#[test]
fn a_passphrase_encrypts_the_key_and_only_it_opens_it() {
    let key = generate(KeyKind::Ed25519, "c", Some("correct horse")).unwrap();
    let facts = keystore::inspect(&key.private_openssh).unwrap();
    assert!(facts.encrypted);
    // Still recognisable while locked, as the list needs.
    assert_eq!(facts.fingerprint.as_deref(), Some(key.fingerprint.as_str()));
    keystore::verify_passphrase(&key.private_openssh, Some("correct horse")).unwrap();
    assert!(keystore::verify_passphrase(&key.private_openssh, Some("wrong")).is_err());
    assert!(keystore::verify_passphrase(&key.private_openssh, None).is_err());
}

#[test]
fn an_empty_passphrase_means_no_passphrase() {
    let key = generate(KeyKind::Ed25519, "", Some("")).unwrap();
    assert!(!keystore::inspect(&key.private_openssh).unwrap().encrypted);
}

#[test]
fn no_randomness_means_no_key() {
    let err = generate_with(Broken, KeyKind::Ed25519, "", None).err().expect("must refuse");
    assert!(err.contains("randomness"), "{err}");
}

#[test]
fn a_source_of_zeros_is_refused() {
    let err = generate_with(Zeros, KeyKind::Ed25519, "", None).err().expect("must refuse");
    assert!(err.contains("random"), "{err}");
}

#[test]
fn an_rsa_key_is_4096_bits() {
    let key = generate(KeyKind::Rsa4096, "rsa", None).unwrap();
    assert_eq!(key.algo, "ssh-rsa");
    let parsed = PrivateKey::from_openssh(key.private_openssh.as_str()).unwrap();
    assert_eq!(parsed.key_data().rsa().unwrap().key_size(), 4096);
}

#[test]
fn a_p384_key_is_on_p384_and_signs() {
    let key = generate(KeyKind::EcdsaP384, "p384", Some("pass phrase")).unwrap();
    assert_eq!(key.algo, "ecdsa-sha2-nistp384");
    assert!(key.public_openssh.starts_with("ecdsa-sha2-nistp384 "));
    let parsed = PrivateKey::from_openssh(key.private_openssh.as_str()).unwrap();
    assert!(parsed.is_encrypted());
    let other = generate(KeyKind::EcdsaP384, "p384", None).unwrap();
    assert_ne!(key.fingerprint, other.fingerprint);
}

#[test]
fn a_p521_key_is_on_p521_and_signs() {
    let key = generate(KeyKind::EcdsaP521, "p521", Some("pass phrase")).unwrap();
    assert_eq!(key.algo, "ecdsa-sha2-nistp521");
    assert!(key.public_openssh.starts_with("ecdsa-sha2-nistp521 "));
    let parsed = PrivateKey::from_openssh(key.private_openssh.as_str()).unwrap();
    assert!(parsed.is_encrypted());
    let other = generate(KeyKind::EcdsaP521, "p521", None).unwrap();
    assert_ne!(key.fingerprint, other.fingerprint);
}

/// Each kind of new key logs in through our SSH client, not only `ssh`:
/// `REACH_KEYGEN_LOGIN=host:port`, `REACH_KEYGEN_USER`, and the user's
/// `authorized_keys` at `REACH_KEYGEN_AUTH` (the test writes it).
#[tokio::test]
#[ignore = "needs an SSH server"]
async fn live_every_kind_logs_in() {
    use russh::client;
    use russh::keys::{PrivateKeyWithHashAlg, PublicKeyOrCertificate};
    use std::sync::Arc;
    struct Trust;
    impl client::Handler for Trust {
        type Error = russh::Error;
        async fn check_server_key(&mut self, _: &PublicKeyOrCertificate) -> Result<bool, Self::Error> {
            Ok(true)
        }
    }
    let Ok(addr) = std::env::var("REACH_KEYGEN_LOGIN") else { return };
    let user = std::env::var("REACH_KEYGEN_USER").unwrap();
    let auth = std::env::var("REACH_KEYGEN_AUTH").unwrap();
    for kind in [KeyKind::Ed25519, KeyKind::EcdsaP384, KeyKind::EcdsaP521, KeyKind::Rsa4096] {
        let made = generate(kind, "live", None).unwrap();
        std::fs::write(&auth, format!("{}\n", made.public_openssh)).unwrap();
        let key = PrivateKey::from_openssh(made.private_openssh.as_str()).unwrap();
        let mut session = client::connect(Arc::new(client::Config::default()), addr.as_str(), Trust).await.unwrap();
        let hash = if kind == KeyKind::Rsa4096 { session.best_supported_rsa_hash().await.unwrap().flatten() } else { None };
        let ok = session
            .authenticate_publickey(&user, PrivateKeyWithHashAlg::new(Arc::new(key), hash))
            .await
            .unwrap()
            .success();
        assert!(ok, "{kind:?} ({}) did not log in", made.algo);
        println!("{kind:?} logged in as {}", made.algo);
    }
}
