//! Changes written back into a vault bundle, as the app's sync writes them
//! (`src-tauri/src/vault/sync_bundle.rs`): each changed item becomes a new
//! sealed record with a higher version, every other record is kept exactly
//! as it was, the body's counter grows by one and the body is sealed again.
//! The header and members are not touched, so the vault's keys and its
//! members stay as its owner set them.
//!
//! The server only takes the result if nobody wrote the vault meanwhile
//! (`If-Match`); the web app then reads it again and repeats its change.

use base64::{engine::general_purpose::STANDARD as BASE64, Engine};
use chacha20poly1305::{
    aead::{Aead, KeyInit, Payload},
    XChaCha20Poly1305, XNonce,
};
use serde::{Deserialize, Serialize};
use zeroize::Zeroizing;

use crate::{
    body_aad, derive, format, info, master_key, organization_master, parse, remote_id, Error, File,
    Identity, OrganizationAccess, Result, BODY_LABEL, RECORD_FORMAT,
};

/// One item to write: new or changed, or (`data: None`) deleted for good.
pub struct Change<'a> {
    pub id: &'a str,
    pub name: &'a str,
    pub category: &'a str,
    pub data: Option<&'a [u8]>,
}

/// The record as sealed, with the writing device, as the app seals it.
#[derive(Serialize, Deserialize)]
struct Record {
    id: String,
    version: i64,
    device: String,
    deleted: bool,
    #[serde(default)]
    name: String,
    #[serde(default)]
    category: String,
    #[serde(default)]
    nonce: String,
    #[serde(default)]
    ciphertext: String,
    #[serde(default)]
    wrapped_dek: String,
    #[serde(default)]
    created_at: i64,
    #[serde(default)]
    updated_at: i64,
}

#[derive(Serialize)]
struct WrappedOut<'a> {
    nonce: [u8; 24],
    ciphertext: &'a [u8],
}

fn random<const N: usize>() -> Result<[u8; N]> {
    let mut out = [0u8; N];
    getrandom::fill(&mut out).map_err(|_| format("no random numbers"))?;
    Ok(out)
}

fn seal(key: &[u8; 32], nonce: [u8; 24], msg: &[u8], aad: &[u8]) -> Result<Vec<u8>> {
    XChaCha20Poly1305::new(key.into())
        .encrypt(&XNonce::from(nonce), Payload { msg, aad })
        .map_err(|_| format("encrypt"))
}

fn record_aad(vault_id: &str, remote: &str) -> Vec<u8> {
    let mut aad = vec![RECORD_FORMAT];
    aad.extend_from_slice(vault_id.as_bytes());
    aad.push(0);
    aad.extend_from_slice(remote.as_bytes());
    aad
}

/// Apply `changes` to a personal or shared vault the identity owns or is a
/// member of. `device` names the writer in each record; `now_ms` is the
/// time (milliseconds) a change's version starts from.
pub fn edit(
    data: &[u8],
    identity: &Identity,
    changes: &[Change<'_>],
    device: &str,
    now_ms: i64,
) -> Result<Vec<u8>> {
    let file = parse(data)?;
    let vault = info(&file)?;
    let master = master_key(&file, &vault, identity)?;
    apply(file, &vault.id, &master, changes, device, now_ms)
}

/// Apply `changes` to an organization vault (see `open_organization`).
#[allow(clippy::too_many_arguments)]
pub fn edit_organization(
    data: &[u8],
    identity: &Identity,
    access: &OrganizationAccess<'_>,
    owner: &str,
    changes: &[Change<'_>],
    device: &str,
    now_ms: i64,
) -> Result<Vec<u8>> {
    if access.role == "viewer" {
        return Err(Error::ReadOnly);
    }
    let file = parse(data)?;
    let vault = info(&file)?;
    let master = organization_master(&file, &vault, identity, access, owner)?;
    apply(file, &vault.id, &master, changes, device, now_ms)
}

fn apply(
    mut file: File,
    vault_id: &str,
    master: &[u8; 32],
    changes: &[Change<'_>],
    device: &str,
    now_ms: i64,
) -> Result<Vec<u8>> {
    let record_key = derive(master.as_ref(), None, b"reach-sync-record-v1");
    let body_key = derive(record_key.as_ref(), None, BODY_LABEL.as_bytes());
    let record_cipher = XChaCha20Poly1305::new((&*record_key).into());

    // The body as a whole: fields this reader does not know are kept.
    let sealed = BASE64.decode(&file.body).map_err(|_| format("body"))?;
    if sealed.len() < 24 {
        return Err(format("body"));
    }
    let aad = body_aad(&file, vault_id)?;
    let plain = Zeroizing::new(
        XChaCha20Poly1305::new((&*body_key).into())
            .decrypt(
                &XNonce::from(<[u8; 24]>::try_from(&sealed[..24]).expect("checked length")),
                Payload {
                    msg: &sealed[24..],
                    aad: &aad,
                },
            )
            .map_err(|_| Error::Decrypt("body".into()))?,
    );
    let mut body: serde_json::Value = serde_json::from_slice(&plain).map_err(|_| format("body"))?;
    let object = body.as_object_mut().ok_or_else(|| format("body"))?;
    let mut records: Vec<(String, String)> = object
        .get("records")
        .map(|r| serde_json::from_value(r.clone()))
        .transpose()
        .map_err(|_| format("body"))?
        .unwrap_or_default();

    let now_secs = now_ms / 1000;
    for change in changes {
        if change.id.is_empty() {
            return Err(format("item id"));
        }
        let remote = remote_id(&record_key, vault_id, change.id);
        let aad = record_aad(vault_id, &remote);
        // What is there now: its version (the new one must be higher) and
        // when the item was made.
        let at = records.iter().position(|(r, _)| *r == remote);
        let previous: Option<Record> = match at {
            Some(i) => {
                let data = BASE64.decode(&records[i].1).map_err(|_| format("record"))?;
                if data.len() < 25 || data[0] != RECORD_FORMAT {
                    return Err(format("record"));
                }
                let nonce: [u8; 24] = data[1..25].try_into().expect("checked length");
                let plain = Zeroizing::new(
                    record_cipher
                        .decrypt(
                            &XNonce::from(nonce),
                            Payload {
                                msg: &data[25..],
                                aad: &aad,
                            },
                        )
                        .map_err(|_| Error::Decrypt("record".into()))?,
                );
                Some(serde_json::from_slice(&plain).map_err(|_| format("record"))?)
            }
            None => None,
        };
        let version = previous
            .as_ref()
            .map_or(now_ms, |p| now_ms.max(p.version.saturating_add(1)));
        let record = match change.data {
            Some(payload) => {
                // The payload under its own key, wrapped by the master key.
                let item_key = Zeroizing::new(random::<32>()?);
                let nonce = random::<24>()?;
                let ciphertext = seal(&item_key, nonce, payload, &[])?;
                let wrap_nonce = random::<24>()?;
                let wrapped = seal(master, wrap_nonce, item_key.as_ref(), &[])?;
                let wrapped_dek = serde_json::to_string(&WrappedOut {
                    nonce: wrap_nonce,
                    ciphertext: &wrapped,
                })
                .map_err(|_| format("item key"))?;
                let created_at = previous
                    .as_ref()
                    .filter(|p| !p.deleted && p.created_at > 0)
                    .map_or(now_secs, |p| p.created_at);
                Record {
                    id: change.id.to_string(),
                    version,
                    device: device.to_string(),
                    deleted: false,
                    name: change.name.to_string(),
                    category: change.category.to_string(),
                    nonce: BASE64.encode(nonce),
                    ciphertext: BASE64.encode(ciphertext),
                    wrapped_dek,
                    created_at,
                    updated_at: now_secs,
                }
            }
            None => Record {
                id: change.id.to_string(),
                version,
                device: device.to_string(),
                deleted: true,
                name: String::new(),
                category: String::new(),
                nonce: String::new(),
                ciphertext: String::new(),
                wrapped_dek: String::new(),
                created_at: 0,
                updated_at: 0,
            },
        };
        let plain = Zeroizing::new(serde_json::to_vec(&record).map_err(|_| format("record"))?);
        let nonce = random::<24>()?;
        let mut out = vec![RECORD_FORMAT];
        out.extend_from_slice(&nonce);
        out.extend_from_slice(&seal(&record_key, nonce, &plain, &aad)?);
        let entry = (remote, BASE64.encode(out));
        match at {
            Some(i) => records[i] = entry,
            None => records.push(entry),
        }
    }
    records.sort_by(|a, b| a.0.cmp(&b.0));

    let counter = object.get("counter").and_then(|c| c.as_i64()).unwrap_or(0);
    object.insert(
        "counter".into(),
        (counter.checked_add(1).ok_or_else(|| format("counter"))?).into(),
    );
    object.insert(
        "records".into(),
        serde_json::to_value(&records).map_err(|_| format("body"))?,
    );
    let plain = Zeroizing::new(serde_json::to_vec(&body).map_err(|_| format("body"))?);
    let nonce = random::<24>()?;
    let mut sealed = nonce.to_vec();
    sealed.extend_from_slice(&seal(&body_key, nonce, &plain, &aad)?);
    file.body = BASE64.encode(sealed);
    serde_json::to_vec(&file).map_err(|_| format("file"))
}
