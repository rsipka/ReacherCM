//! Client-side encryption for the account's terminal history relay.

use base64::{engine::general_purpose::STANDARD as BASE64, Engine};
use chacha20poly1305::{
    aead::{Aead, KeyInit, Payload},
    XChaCha20Poly1305, XNonce,
};
use hkdf::Hkdf;
use serde::{Deserialize, Serialize};
use sha2::Sha256;
use zeroize::Zeroizing;

use super::store::sync::{Deletion, Entry, RecordKind};

const VERSION: u8 = 1;
const NONCE_BYTES: usize = 24;
const TAG_BYTES: usize = 16;
const MAX_RECORD_BYTES: usize = 32 << 10;
const RECORD_OVERHEAD: usize = 1 + NONCE_BYTES + TAG_BYTES;

#[derive(Serialize, Deserialize)]
#[serde(tag = "type", content = "record", rename_all = "snake_case")]
pub(super) enum Change {
    Entry(Box<Entry>),
    Deletion(Deletion),
}

#[derive(Serialize, Deserialize)]
pub(super) struct Envelope {
    id: String,
    #[serde(default, skip_serializing_if = "String::is_empty")]
    run_id: String,
    deleted: bool,
    ciphertext: String,
}

pub(super) struct Cipher {
    encryption: Zeroizing<[u8; 32]>,
    ids: Zeroizing<[u8; 32]>,
}

impl Cipher {
    /// Derive separate keys for payloads and opaque routing IDs. The
    /// namespace is the same on every device enrolled for this vault.
    pub(super) fn new(key: &[u8; 32], namespace: &str) -> Self {
        let kdf = Hkdf::<Sha256>::new(Some(b"reacher-terminal-history-v1"), key);
        let mut encryption = Zeroizing::new([0; 32]);
        let mut id_key = Zeroizing::new([0; 32]);
        kdf.expand_multi_info(
            &[b"encryption\0", namespace.as_bytes()],
            encryption.as_mut(),
        )
        .expect("32 bytes is a valid HKDF output size");
        kdf.expand_multi_info(&[b"routing\0", namespace.as_bytes()], id_key.as_mut())
            .expect("32 bytes is a valid HKDF output size");
        Self {
            encryption,
            ids: id_key,
        }
    }

    pub(super) fn seal(&self, change: &Change) -> Result<Envelope, String> {
        let mut envelope = self.envelope_for(change);
        let plaintext = Zeroizing::new(
            serde_json::to_vec(change).map_err(|_| "Could not encode a terminal history change")?,
        );
        if plaintext.len() > MAX_RECORD_BYTES - RECORD_OVERHEAD {
            return Err("Terminal history record exceeds the server size limit".into());
        }
        let nonce: [u8; NONCE_BYTES] = rand::random();
        let ciphertext = XChaCha20Poly1305::new((&*self.encryption).into())
            .encrypt(
                &XNonce::from(nonce),
                Payload {
                    msg: &plaintext,
                    aad: &envelope.associated_data(),
                },
            )
            .map_err(|_| "Could not encrypt a terminal history change")?;
        let mut bytes = Vec::with_capacity(1 + nonce.len() + ciphertext.len());
        bytes.push(VERSION);
        bytes.extend_from_slice(&nonce);
        bytes.extend_from_slice(&ciphertext);
        envelope.ciphertext = BASE64.encode(bytes);
        Ok(envelope)
    }

    pub(super) fn open(&self, envelope: &Envelope) -> Result<Change, String> {
        if !valid_id(&envelope.id)
            || (envelope.deleted && !envelope.run_id.is_empty())
            || (!envelope.deleted && !valid_id(&envelope.run_id))
            || envelope.ciphertext.len() > MAX_RECORD_BYTES.div_ceil(3) * 4
        {
            return Err("Invalid terminal history envelope".into());
        }
        let bytes = BASE64
            .decode(&envelope.ciphertext)
            .map_err(|_| "Invalid terminal history encoding")?;
        if bytes.len() <= RECORD_OVERHEAD || bytes.len() > MAX_RECORD_BYTES || bytes[0] != VERSION {
            return Err("Unsupported terminal history record format".into());
        }
        let nonce: [u8; NONCE_BYTES] = bytes[1..1 + NONCE_BYTES]
            .try_into()
            .expect("the envelope length was checked");
        let plaintext = Zeroizing::new(
            XChaCha20Poly1305::new((&*self.encryption).into())
                .decrypt(
                    &XNonce::from(nonce),
                    Payload {
                        msg: &bytes[1 + NONCE_BYTES..],
                        aad: &envelope.associated_data(),
                    },
                )
                .map_err(|_| "Could not authenticate a terminal history change")?,
        );
        let change =
            serde_json::from_slice(&plaintext).map_err(|_| "Invalid terminal history payload")?;
        let expected = self.envelope_for(&change);
        if envelope.id != expected.id
            || envelope.run_id != expected.run_id
            || envelope.deleted != expected.deleted
        {
            return Err("Terminal history payload was filed under the wrong ID".into());
        }
        Ok(change)
    }

    fn opaque_id(&self, kind: RecordKind, sync_id: &str) -> String {
        let mut tag = [0; 16];
        Hkdf::<Sha256>::new(None, self.ids.as_ref())
            .expand_multi_info(
                &[kind.name().as_bytes(), b"\0", sync_id.as_bytes()],
                &mut tag,
            )
            .expect("16 bytes is a valid HKDF output size");
        tag.iter().map(|byte| format!("{byte:02x}")).collect()
    }

    fn envelope_for(&self, change: &Change) -> Envelope {
        let (kind, sync_id, run_id) = match change {
            Change::Entry(entry) => {
                let (kind, run) = entry.routing();
                (
                    kind,
                    entry.sync_id.as_str(),
                    self.opaque_id(RecordKind::Run, run),
                )
            }
            Change::Deletion(deletion) => (deletion.kind, deletion.sync_id.as_str(), String::new()),
        };
        Envelope {
            id: self.opaque_id(kind, sync_id),
            run_id,
            deleted: matches!(change, Change::Deletion(_)),
            ciphertext: String::new(),
        }
    }
}

fn valid_id(id: &str) -> bool {
    id.len() == 32
        && id
            .bytes()
            .all(|b| b.is_ascii_digit() || (b'a'..=b'f').contains(&b))
}

impl Envelope {
    fn associated_data(&self) -> Vec<u8> {
        let mut aad = Vec::with_capacity(2 + self.id.len() + self.run_id.len());
        aad.extend_from_slice(&[VERSION, self.deleted.into()]);
        aad.extend_from_slice(self.id.as_bytes());
        aad.extend_from_slice(self.run_id.as_bytes());
        aad
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn tombstones_are_authenticated_and_scoped_to_the_personal_vault() {
        let a = Cipher::new(&[7; 32], "https://example.com/personal-vault");
        let b = Cipher::new(&[7; 32], "https://example.com/personal-vault");
        let other = Cipher::new(&[7; 32], "https://example.com/other-vault");
        let id = "0123456789abcdef0123456789abcdef";
        let deletion = Change::Deletion(Deletion {
            kind: RecordKind::Run,
            sync_id: id.into(),
        });
        let mut wire = a.seal(&deletion).unwrap();
        assert_ne!(wire.id, id);
        assert_ne!(wire.id, other.seal(&deletion).unwrap().id);
        let decoded = BASE64.decode(&wire.ciphertext).unwrap();
        assert!(!decoded
            .windows(id.len())
            .any(|window| window == id.as_bytes()));
        let Change::Deletion(opened) = b.open(&wire).unwrap() else {
            panic!("expected a deletion");
        };
        assert_eq!(opened.sync_id, id);
        assert!(opened.kind == RecordKind::Run);
        assert!(other.open(&wire).is_err());
        wire.id = "aaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaa".into();
        assert!(b.open(&wire).is_err());
    }

    /// The web app opens these records with the vault reader crate
    /// (crates/vault-reader/src/history.rs): both must agree on keys and format.
    #[test]
    fn the_web_app_opens_what_the_app_seals() {
        use reachercm_vault_reader::history::{Change as WebChange, Envelope as WebEnvelope, HistoryKey};
        let master = [9u8; 32];
        let vault_id = "6f9619ff-8b86-d011-b42d-00cf4fc964ff";
        let record = crate::vault::sync_record::RecordKey::derive(&crate::vault::types::Dek::new(master), vault_id).unwrap();
        let app = Cipher::new(&record.subkey("reach-terminal-history-relay-v1").unwrap(), vault_id);
        let web = HistoryKey::for_master(&master, vault_id);
        let browser = web.seal_command(serde_json::from_value(serde_json::json!({
            "id": "0123456789abcdef0123456789abcdef", "run": "fedcba9876543210fedcba9876543210",
            "started": 1, "at": 2, "text": "uptime", "redacted": false,
            "sessionId": "s1", "name": "web", "host": "localhost"
        })).unwrap()).unwrap();
        let envelope = serde_json::from_value(serde_json::to_value(browser).unwrap()).unwrap();
        let opened = serde_json::to_value(app.open(&envelope).unwrap()).unwrap();
        assert_eq!(opened["record"]["content"]["text"], "uptime");
        assert_eq!(opened["record"]["run"]["meta"]["sessionId"], "s1");
        let entry: Entry = serde_json::from_value(serde_json::json!({
            "syncId": "0123456789abcdef0123456789abcdef",
            "run": {
                "syncId": "fedcba9876543210fedcba9876543210",
                "meta": {"sessionId": "s1", "name": "web", "protocol": "ssh", "host": "10.0.0.5", "user": "admin"},
                "device": "laptop", "started": 1, "ended": null
            },
            "content": {"kind": "command", "at": 1700000000000i64, "text": "uptime", "cwd": "/root", "exit": 0, "redacted": false}
        }))
        .unwrap();
        let wire = |change: &Change| {
            let sealed = serde_json::to_value(app.seal(change).unwrap()).unwrap();
            serde_json::from_value::<WebEnvelope>(sealed).unwrap()
        };
        let mut sealed = wire(&Change::Entry(Box::new(entry)));
        match web.open(&sealed).unwrap() {
            WebChange::Command { sync_id, run, at, text, cwd, exit, session_id, host, device, .. } => {
                assert_eq!(sync_id, "0123456789abcdef0123456789abcdef");
                assert_eq!(run, "fedcba9876543210fedcba9876543210");
                assert_eq!((at, text.as_str(), cwd.as_deref(), exit), (1700000000000, "uptime", Some("/root"), Some(0)));
                assert_eq!((session_id.as_deref(), host.as_str(), device.as_str()), (Some("s1"), "10.0.0.5", "laptop"));
            }
            other => panic!("expected a command, got {other:?}"),
        }
        let deletion = wire(&Change::Deletion(Deletion { kind: RecordKind::Run, sync_id: "fedcba9876543210fedcba9876543210".into() }));
        assert_eq!(
            web.open(&deletion).unwrap(),
            WebChange::Deleted { kind: "run".into(), sync_id: "fedcba9876543210fedcba9876543210".into() }
        );
        // Filed under another id, or sealed for another vault: refused.
        sealed.run_id = "aaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaa".into();
        assert!(web.open(&sealed).is_err());
        assert!(HistoryKey::for_master(&master, "another").open(&deletion).is_err());
    }
}
