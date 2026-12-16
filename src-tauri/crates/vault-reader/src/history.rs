//! The account's synced terminal history, read in the web app: the same
//! records the app keeps in step across devices (`src-tauri/src/history/
//! sync_cipher.rs`), opened with the personal vault's key. The server only
//! ever holds them sealed, under opaque ids.
//!
//! - The relay key: HKDF(record key, `reach-terminal-history-relay-v1`).
//! - From it, HKDF-SHA256 (salt `reacher-terminal-history-v1`): the payload
//!   key (info `encryption\0` + vault id) and the id key (`routing\0` +
//!   vault id).
//! - Each record: version 1, a 24-byte nonce, XChaCha20-Poly1305 of the
//!   change as JSON; bound to its opaque id, run id and deleted flag.

use base64::{engine::general_purpose::STANDARD as BASE64, Engine};
use chacha20poly1305::{
    aead::{Aead, KeyInit, Payload},
    XChaCha20Poly1305, XNonce,
};
use hkdf::Hkdf;
use serde::{Deserialize, Serialize};
use sha2::Sha256;
use zeroize::Zeroizing;

use crate::{derive, format, master_key, parse, Error, Identity, Result};

const VERSION: u8 = 1;
const NONCE_BYTES: usize = 24;
const TAG_BYTES: usize = 16;
const MAX_RECORD_BYTES: usize = 32 << 10;
const RECORD_OVERHEAD: usize = 1 + NONCE_BYTES + TAG_BYTES;
const RELAY_LABEL: &[u8] = b"reach-terminal-history-relay-v1";

/// A record as the server lists it.
#[derive(Deserialize, Serialize)]
pub struct Envelope {
    pub id: String,
    #[serde(default)]
    pub run_id: String,
    pub deleted: bool,
    pub ciphertext: String,
}

/// What a record holds: a command, or the removal of a command or a whole
/// run. Output records (the app does not sync them) are passed over.
#[derive(Debug, Serialize, PartialEq)]
#[serde(tag = "type", rename_all = "camelCase")]
pub enum Change {
    #[serde(rename_all = "camelCase")]
    Command {
        sync_id: String,
        run: String,
        at: i64,
        text: String,
        cwd: Option<String>,
        exit: Option<i64>,
        redacted: bool,
        session_id: Option<String>,
        name: String,
        protocol: String,
        host: String,
        user: String,
        device: String,
    },
    #[serde(rename_all = "camelCase")]
    Deleted { kind: String, sync_id: String },
    Other,
}

// The app's records (src-tauri/src/history/store_sync.rs and sync_cipher.rs).
#[derive(Deserialize)]
#[serde(tag = "type", content = "record", rename_all = "snake_case")]
enum WireChange {
    Entry(WireEntry),
    Deletion(WireDeletion),
}

#[derive(Deserialize)]
#[serde(rename_all = "camelCase")]
struct WireDeletion {
    kind: String,
    sync_id: String,
}

#[derive(Deserialize)]
#[serde(rename_all = "camelCase")]
struct WireEntry {
    sync_id: String,
    run: WireRun,
    content: WireContent,
}

#[derive(Deserialize)]
#[serde(rename_all = "camelCase")]
struct WireRun {
    sync_id: String,
    meta: WireMeta,
    #[serde(default)]
    device: String,
}

#[derive(Deserialize, Default)]
#[serde(default, rename_all = "camelCase")]
struct WireMeta {
    session_id: Option<String>,
    name: String,
    protocol: String,
    host: String,
    user: String,
}

#[derive(Deserialize)]
#[serde(tag = "kind", rename_all = "snake_case")]
enum WireContent {
    Command {
        at: i64,
        text: String,
        cwd: Option<String>,
        exit: Option<i64>,
        #[serde(default)]
        redacted: bool,
    },
    Output {},
}

/// Only scrubbed commands can be written by the web client.
#[derive(Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct BrowserCommand {
    id: String,
    run: String,
    started: i64,
    at: i64,
    text: String,
    session_id: Option<String>,
    name: String,
    host: String,
    redacted: bool,
}

/// The keys for one personal vault's history stream.
pub struct HistoryKey {
    encryption: Zeroizing<[u8; 32]>,
    ids: Zeroizing<[u8; 32]>,
}

impl HistoryKey {
    /// From the relay key and the vault's id (the app's `Cipher::new`).
    pub fn new(relay: &[u8; 32], vault_id: &str) -> Self {
        let kdf = Hkdf::<Sha256>::new(Some(b"reacher-terminal-history-v1"), relay);
        let mut encryption = Zeroizing::new([0; 32]);
        let mut ids = Zeroizing::new([0; 32]);
        kdf.expand_multi_info(&[b"encryption\0", vault_id.as_bytes()], encryption.as_mut())
            .expect("32 bytes is a valid HKDF output size");
        kdf.expand_multi_info(&[b"routing\0", vault_id.as_bytes()], ids.as_mut())
            .expect("32 bytes is a valid HKDF output size");
        Self { encryption, ids }
    }

    /// For the personal vault in `bundle`, which `identity` must own.
    pub fn for_bundle(bundle: &[u8], identity: &Identity) -> Result<Self> {
        let file = parse(bundle)?;
        let vault = crate::info(&file)?;
        if vault.owner != identity.user_uuid {
            return Err(Error::NotMember);
        }
        let master = master_key(&file, &vault, identity)?;
        let id = uuid::Uuid::parse_str(&vault.id).map_err(|_| format("vault id"))?.to_string();
        Ok(Self::for_master(&master, &id))
    }

    /// From a vault's master key, as the app's `RecordKey::subkey`.
    pub fn for_master(master: &[u8; 32], vault_id: &str) -> Self {
        let record = derive(master.as_ref(), None, b"reach-sync-record-v1");
        let relay = derive(record.as_ref(), None, RELAY_LABEL);
        Self::new(&relay, vault_id)
    }

    pub fn seal_command(&self, command: BrowserCommand) -> Result<Envelope> {
        let c = command;
        if !valid_id(&c.id) || !valid_id(&c.run) || c.text.trim().is_empty() {
            return Err(format("history command"));
        }
        let mut envelope = Envelope {
            id: self.opaque_id("command", &c.id),
            run_id: self.opaque_id("run", &c.run),
            deleted: false,
            ciphertext: String::new(),
        };
        // Include the desktop Run fields even though the picker ignores them.
        let plain = Zeroizing::new(serde_json::to_vec(&serde_json::json!({
            "type": "entry",
            "record": {
                "syncId": c.id,
                "run": {
                    "syncId": c.run, "device": "Web", "started": c.started, "ended": null,
                    "meta": {"sessionId": c.session_id, "name": c.name, "protocol": "ssh", "host": c.host, "user": ""}
                },
                "content": {"kind": "command", "at": c.at, "text": c.text, "redacted": c.redacted,
                            "cwd": null, "exit": null}
            }
        })).map_err(|_| format("history command"))?);
        if plain.len() + RECORD_OVERHEAD > MAX_RECORD_BYTES {
            return Err(format("history record"));
        }
        let mut nonce = [0; NONCE_BYTES];
        getrandom::fill(&mut nonce).map_err(|_| format("history nonce"))?;
        let sealed = XChaCha20Poly1305::new((&*self.encryption).into())
            .encrypt(&XNonce::from(nonce), Payload { msg: &plain, aad: &aad(&envelope) })
            .map_err(|_| format("history encryption"))?;
        let mut bytes = vec![VERSION];
        bytes.extend_from_slice(&nonce);
        bytes.extend_from_slice(&sealed);
        envelope.ciphertext = BASE64.encode(bytes);
        Ok(envelope)
    }

    /// Open one record; a record that does not authenticate is an error.
    pub fn open(&self, envelope: &Envelope) -> Result<Change> {
        if !valid_id(&envelope.id)
            || (envelope.deleted && !envelope.run_id.is_empty())
            || (!envelope.deleted && !valid_id(&envelope.run_id))
            || envelope.ciphertext.len() > MAX_RECORD_BYTES.div_ceil(3) * 4
        {
            return Err(format("history record"));
        }
        let bytes = BASE64.decode(&envelope.ciphertext).map_err(|_| format("history record"))?;
        if bytes.len() <= RECORD_OVERHEAD || bytes.len() > MAX_RECORD_BYTES {
            return Err(format("history record"));
        }
        if bytes[0] != VERSION {
            return Err(Error::NewerFormat);
        }
        let nonce: [u8; NONCE_BYTES] = bytes[1..1 + NONCE_BYTES].try_into().expect("checked length");
        let plain = Zeroizing::new(
            XChaCha20Poly1305::new((&*self.encryption).into())
                .decrypt(&XNonce::from(nonce), Payload { msg: &bytes[1 + NONCE_BYTES..], aad: &aad(envelope) })
                .map_err(|_| Error::Decrypt("history record".into()))?,
        );
        let change: WireChange = serde_json::from_slice(&plain).map_err(|_| format("history record"))?;
        // Filed under the ids its content gives, as the app checks.
        let (kind, sync_id, run_id) = match &change {
            WireChange::Entry(entry) => {
                let kind = match entry.content {
                    WireContent::Command { .. } => "command",
                    WireContent::Output { .. } => "output",
                };
                (kind, entry.sync_id.as_str(), self.opaque_id("run", &entry.run.sync_id))
            }
            WireChange::Deletion(d) => (d.kind.as_str(), d.sync_id.as_str(), String::new()),
        };
        if envelope.id != self.opaque_id(kind, sync_id)
            || envelope.run_id != run_id
            || envelope.deleted != matches!(change, WireChange::Deletion(_))
        {
            return Err(Error::Decrypt("history record".into()));
        }
        Ok(match change {
            WireChange::Entry(WireEntry { sync_id, run, content: WireContent::Command { at, text, cwd, exit, redacted } }) => {
                Change::Command {
                    sync_id,
                    run: run.sync_id,
                    at,
                    text,
                    cwd,
                    exit,
                    redacted,
                    session_id: run.meta.session_id,
                    name: run.meta.name,
                    protocol: run.meta.protocol,
                    host: run.meta.host,
                    user: run.meta.user,
                    device: run.device,
                }
            }
            WireChange::Entry(_) => Change::Other,
            WireChange::Deletion(d) => Change::Deleted { kind: d.kind, sync_id: d.sync_id },
        })
    }

    fn opaque_id(&self, kind: &str, sync_id: &str) -> String {
        let mut tag = [0; 16];
        Hkdf::<Sha256>::new(None, self.ids.as_ref())
            .expand_multi_info(&[kind.as_bytes(), b"\0", sync_id.as_bytes()], &mut tag)
            .expect("16 bytes is a valid HKDF output size");
        tag.iter().map(|b| format!("{b:02x}")).collect()
    }
}

fn valid_id(id: &str) -> bool {
    id.len() == 32 && id.bytes().all(|b| b.is_ascii_digit() || (b'a'..=b'f').contains(&b))
}

fn aad(envelope: &Envelope) -> Vec<u8> {
    let mut aad = Vec::with_capacity(2 + envelope.id.len() + envelope.run_id.len());
    aad.extend_from_slice(&[VERSION, envelope.deleted.into()]);
    aad.extend_from_slice(envelope.id.as_bytes());
    aad.extend_from_slice(envelope.run_id.as_bytes());
    aad
}

#[cfg(test)]
mod tests {
    use super::*;

    /// Seal as the app does (src-tauri/src/history/sync_cipher.rs; the app's
    /// own test `the_web_app_opens_what_the_app_seals` uses the real thing).
    fn seal(key: &HistoryKey, id: &str, run_id: &str, deleted: bool, plain: &[u8]) -> Envelope {
        let mut envelope = Envelope { id: id.into(), run_id: run_id.into(), deleted, ciphertext: String::new() };
        let nonce = [5u8; NONCE_BYTES];
        let sealed = XChaCha20Poly1305::new((&*key.encryption).into())
            .encrypt(&XNonce::from(nonce), Payload { msg: plain, aad: &aad(&envelope) })
            .unwrap();
        let mut bytes = vec![VERSION];
        bytes.extend_from_slice(&nonce);
        bytes.extend_from_slice(&sealed);
        envelope.ciphertext = BASE64.encode(bytes);
        envelope
    }

    #[test]
    fn opens_commands_and_deletions_filed_under_their_ids() {
        let key = HistoryKey::for_master(&[3; 32], "6f9619ff-8b86-d011-b42d-00cf4fc964ff");
        let command = br#"{"type":"entry","record":{"syncId":"0123456789abcdef0123456789abcdef","run":{"syncId":"fedcba9876543210fedcba9876543210","meta":{"sessionId":"s1","name":"web","protocol":"ssh","host":"10.0.0.5","user":"admin"},"device":"laptop","started":1,"ended":null},"content":{"kind":"command","at":5,"text":"uptime","cwd":null,"exit":1,"redacted":false}}}"#;
        let id = key.opaque_id("command", "0123456789abcdef0123456789abcdef");
        let run = key.opaque_id("run", "fedcba9876543210fedcba9876543210");
        let Change::Command { text, exit, session_id, .. } = key.open(&seal(&key, &id, &run, false, command)).unwrap() else {
            panic!("expected a command");
        };
        assert_eq!((text.as_str(), exit, session_id.as_deref()), ("uptime", Some(1), Some("s1")));
        // Under another id, or with the deleted flag flipped: refused.
        assert!(key.open(&seal(&key, &run, &run, false, command)).is_err());
        let mut flipped = seal(&key, &id, &run, false, command);
        flipped.deleted = true;
        flipped.run_id.clear();
        assert!(key.open(&flipped).is_err());

        let output = br#"{"type":"entry","record":{"syncId":"0123456789abcdef0123456789abcdee","run":{"syncId":"fedcba9876543210fedcba9876543210","meta":{"protocol":"ssh"},"device":"","started":1,"ended":null},"content":{"kind":"output","first":1,"last":2,"text":"x","redacted":false}}}"#;
        let out_id = key.opaque_id("output", "0123456789abcdef0123456789abcdee");
        assert_eq!(key.open(&seal(&key, &out_id, &run, false, output)).unwrap(), Change::Other);

        let deletion = br#"{"type":"deletion","record":{"kind":"run","syncId":"fedcba9876543210fedcba9876543210"}}"#;
        let del_id = key.opaque_id("run", "fedcba9876543210fedcba9876543210");
        assert_eq!(
            key.open(&seal(&key, &del_id, "", true, deletion)).unwrap(),
            Change::Deleted { kind: "run".into(), sync_id: "fedcba9876543210fedcba9876543210".into() }
        );
        // Another vault's key does not open it.
        let other = HistoryKey::for_master(&[3; 32], "another");
        assert!(other.open(&seal(&key, &del_id, "", true, deletion)).is_err());
    }
}
