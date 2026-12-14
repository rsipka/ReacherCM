//! A vault as one file, for the stores that hold files (see
//! [`crate::vault::sync_store`]), and the sync against it.
//!
//! The file is JSON: the vault's header and members in the clear, as Turso
//! holds them (a device needs them to unlock the vault, and they carry no
//! secret: the master key in them is wrapped), and a sealed body. The body
//! holds a counter and every record, each sealed on its own as for Turso
//! (see [`crate::vault::sync_record`]). The body's seal binds the header, so
//! a header changed by anyone else does not open, and the counter lets a
//! device notice a store that serves an older file than one it has read.
//!
//! A sync reads the file, merges every record into the local file, and, if
//! this device has changes, writes the file back with them: only if nobody
//! wrote it meanwhile, otherwise it reads and merges again.

use std::collections::BTreeMap;

use base64::{engine::general_purpose::STANDARD as BASE64, Engine};
use chacha20poly1305::{
    aead::{Aead, KeyInit, Payload},
    XChaCha20Poly1305, XNonce,
};
use libsql::{Connection, Value};
use serde::{Deserialize, Serialize};
use sha2::{Digest, Sha256};
use zeroize::Zeroizing;

use crate::vault::error::VaultError;
use crate::vault::sync_engine::{self, merge, mirror_header, outgoing, sent, Report, Target};
use crate::vault::sync_local;
use crate::vault::sync_record::{Record, RecordKey};
use crate::vault::sync_store::Store;

const FORMAT: u8 = 1;
const BODY_LABEL: &str = "reach-bundle-v1";

/// `sync_state`: the highest counter read or written.
pub const STATE_COUNTER: &str = "bundle_counter";
const STATE_RESTORE_COUNTER: &str = "bundle_restore_counter";

/// A deletion is kept this long, for devices that have not synced since.
/// One that comes back later still loses the record: what it holds, unchanged
/// and missing from the file, was deleted elsewhere.
const TOMBSTONE_MS: i64 = 90 * 24 * 3600 * 1000;

const ATTEMPTS: usize = 4;

/// The file as stored.
#[derive(Serialize, Deserialize)]
struct File {
    format: u8,
    header: Vec<serde_json::Value>,
    #[serde(default)]
    members: Vec<Vec<serde_json::Value>>,
    body: String,
}

#[derive(Serialize, Deserialize, Default)]
struct Body {
    counter: i64,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    restore_counter: Option<i64>,
    /// Remote id and sealed record, base64.
    records: Vec<(String, String)>,
}

/// A header row and its member rows, as the local file stores them.
pub type HeaderRows = (Vec<Value>, Vec<Vec<Value>>);

fn to_json(v: &Value) -> serde_json::Value {
    match v {
        Value::Null => serde_json::Value::Null,
        Value::Integer(i) => serde_json::json!({ "i": i }),
        Value::Real(r) => serde_json::json!({ "r": r }),
        Value::Text(t) => serde_json::json!({ "t": t }),
        Value::Blob(b) => serde_json::json!({ "b": BASE64.encode(b) }),
    }
}

fn from_json(v: &serde_json::Value) -> Result<Value, VaultError> {
    let bad = || VaultError::SerializationError("the vault file's header is damaged".into());
    if v.is_null() {
        return Ok(Value::Null);
    }
    let obj = v.as_object().ok_or_else(bad)?;
    if let Some(i) = obj.get("i") {
        return i.as_i64().map(Value::Integer).ok_or_else(bad);
    }
    if let Some(r) = obj.get("r") {
        return r.as_f64().map(Value::Real).ok_or_else(bad);
    }
    if let Some(t) = obj.get("t") {
        return t.as_str().map(|s| Value::Text(s.to_string())).ok_or_else(bad);
    }
    if let Some(b) = obj.get("b") {
        let s = b.as_str().ok_or_else(bad)?;
        return BASE64.decode(s).map(Value::Blob).map_err(|_| bad());
    }
    Err(bad())
}

fn aad(vault_id: &str, header: &[serde_json::Value], members: &[Vec<serde_json::Value>]) -> Result<Vec<u8>, VaultError> {
    let mut digest = Sha256::new();
    digest.update(serde_json::to_vec(header)?);
    digest.update([0]);
    digest.update(serde_json::to_vec(members)?);
    let mut out = vec![FORMAT];
    out.extend_from_slice(BODY_LABEL.as_bytes());
    out.push(0);
    out.extend_from_slice(vault_id.as_bytes());
    out.push(0);
    out.extend_from_slice(&digest.finalize());
    Ok(out)
}

fn parse(data: &[u8]) -> Result<File, VaultError> {
    let file: File = serde_json::from_slice(data)
        .map_err(|_| VaultError::SerializationError("the sync location holds a file Reacher CM cannot read".into()))?;
    if file.format != FORMAT {
        return Err(VaultError::SyncError(
            "The vault file was written by a newer Reacher CM. Update Reacher CM on this device.".into(),
        ));
    }
    Ok(file)
}

/// The header and members a vault file holds; no key is needed for them.
pub fn read_header(data: &[u8]) -> Result<HeaderRows, VaultError> {
    let file = parse(data)?;
    let header = file.header.iter().map(from_json).collect::<Result<Vec<_>, _>>()?;
    if header.len() != 7 {
        return Err(VaultError::SerializationError("the vault file's header is damaged".into()));
    }
    let members = file
        .members
        .iter()
        .map(|m| m.iter().map(from_json).collect::<Result<Vec<_>, _>>())
        .collect::<Result<Vec<_>, _>>()?;
    Ok((header, members))
}

fn header_id(header: &[Value]) -> Option<&str> {
    match header.first() {
        Some(Value::Text(id)) => Some(id),
        _ => None,
    }
}

/// Write a vault file.
fn seal(key: &RecordKey, rows: &HeaderRows, body: &Body) -> Result<Vec<u8>, VaultError> {
    let header: Vec<_> = rows.0.iter().map(to_json).collect();
    let members: Vec<Vec<_>> = rows.1.iter().map(|m| m.iter().map(to_json).collect()).collect();
    let body_key = key.subkey(BODY_LABEL)?;
    let plain = Zeroizing::new(serde_json::to_vec(body)?);
    let nonce: [u8; 24] = rand::random();
    let ct = XChaCha20Poly1305::new((&*body_key).into())
        .encrypt(&XNonce::from(nonce), Payload { msg: &plain, aad: &aad(key.vault_id(), &header, &members)? })
        .map_err(|e| VaultError::EncryptionError(e.to_string()))?;
    let mut sealed = Vec::with_capacity(24 + ct.len());
    sealed.extend_from_slice(&nonce);
    sealed.extend_from_slice(&ct);
    let file = File { format: FORMAT, header, members, body: BASE64.encode(sealed) };
    Ok(serde_json::to_vec(&file)?)
}

/// Read a vault file: its header and members, and its body.
fn open(key: &RecordKey, data: &[u8]) -> Result<(HeaderRows, Body), VaultError> {
    let rows = read_header(data)?;
    if header_id(&rows.0) != Some(key.vault_id()) {
        return Err(VaultError::SyncError(
            "The sync location holds another vault than this one. Choose an empty folder or repository.".into(),
        ));
    }
    let file = parse(data)?;
    let sealed = BASE64
        .decode(&file.body)
        .map_err(|_| VaultError::SerializationError("the vault file is damaged".into()))?;
    if sealed.len() < 24 {
        return Err(VaultError::SerializationError("the vault file is damaged".into()));
    }
    let body_key = key.subkey(BODY_LABEL)?;
    let nonce: [u8; 24] = sealed[..24].try_into().expect("checked length");
    let plain = Zeroizing::new(
        XChaCha20Poly1305::new((&*body_key).into())
            .decrypt(&XNonce::from(nonce), Payload { msg: &sealed[24..], aad: &aad(key.vault_id(), &file.header, &file.members)? })
            .map_err(|_| VaultError::DecryptionError("the vault file does not open with this vault's key, or was changed".into()))?,
    );
    let body: Body = serde_json::from_slice(&plain)?;
    Ok((rows, body))
}

pub(super) fn reencrypt_row(
    row: &mut sync_local::Row,
    previous: &super::types::Dek,
    next: &super::types::Dek,
) -> Result<(), VaultError> {
    use super::{crypto, types::EncryptedPayload};
    use secrecy::ExposeSecret;

    let nonce = row.nonce.as_slice().try_into()
        .map_err(|_| VaultError::DecryptionError("Invalid record nonce".into()))?;
    let previous_payload = EncryptedPayload {
        nonce,
        ciphertext: std::mem::take(&mut row.ciphertext),
        wrapped_dek: serde_json::from_str(&row.wrapped_dek)?,
    };
    let plain = crypto::decrypt_secret(previous, &previous_payload)?;
    let payload = crypto::encrypt_secret(next, plain.expose_secret())?;
    row.nonce = payload.nonce.to_vec();
    row.ciphertext = payload.ciphertext;
    row.wrapped_dek = serde_json::to_string(&payload.wrapped_dek)?;
    Ok(())
}

pub(super) fn rotate(
    vault: &str,
    data: &[u8],
    previous: &super::types::Dek,
    next: &super::types::Dek,
) -> Result<Vec<u8>, VaultError> {
    let previous_key = RecordKey::derive(previous, vault)?;
    let next_key = RecordKey::derive(next, vault)?;
    let (mut rows, mut body) = open(&previous_key, data)?;
    if !rows.1.is_empty() {
        return Err(VaultError::SyncError("Invalid organization vault member header".into()));
    }
    // Rotated keys use an owner envelope on the server, including when the
    // original creator no longer owns the vault.
    rows.0[6] = Value::Text("null".into());
    body.counter = body.counter.checked_add(1)
        .ok_or_else(|| VaultError::SyncError("Invalid vault bundle counter".into()))?;
    for (id, sealed) in &mut body.records {
        let bytes = BASE64.decode(&*sealed)
            .map_err(|_| VaultError::DecryptionError("Invalid sealed record".into()))?;
        let mut record = previous_key.open(id, &bytes)?;
        if let Some(row) = &mut record.row {
            reencrypt_row(row, previous, next)?;
        }
        *id = next_key.remote_id(&record.id);
        *sealed = BASE64.encode(next_key.seal(&record)?);
    }
    seal(&next_key, &rows, &body)
}

pub(crate) fn verify(key: &RecordKey, data: &[u8]) -> Result<HeaderRows, VaultError> {
    open(key, data).map(|(rows, _)| rows)
}

async fn counter_seen(local: &Connection) -> Result<i64, VaultError> {
    Ok(sync_local::state(local, STATE_COUNTER).await?.and_then(|v| v.parse().ok()).unwrap_or(0))
}

/// Re-author the reviewed snapshot with the active vault key and newer record
/// stamps. Only the unlocked client's explicit restore action calls this.
pub(crate) async fn complete_restore(
    target: &Target,
    account: &super::sync_account_store::AccountTarget,
    review: &super::sync_account_store::RestoreReview,
) -> Result<(), VaultError> {
    let historical_data = account.restore_snapshot(review).await?;
    let (active_data, active_revision) = account.get().await?
        .ok_or_else(|| VaultError::SyncError("The active vault changed. Review the restore again.".into()))?;
    let digest = format!("\"{}\"", super::sync_store::revision_of(&active_data));
    if active_revision != review.active_revision || digest != active_revision {
        return Err(VaultError::SyncError("The active vault changed. Review the restore again.".into()));
    }
    let local = sync_engine::open_local(&target.local_path).await?;
    let bytes = rebuild_restore(&target.key, &target.device, &active_data, &historical_data, counter_seen(&local).await?)?;
    account.publish_restore(review, &bytes).await
}

fn restore_records(key: &RecordKey, body: Body) -> Result<BTreeMap<String, Record>, VaultError> {
    let mut records = BTreeMap::new();
    for (remote_id, encoded) in body.records {
        let sealed = BASE64.decode(encoded).map_err(|_| VaultError::SerializationError("Invalid record in vault restore".into()))?;
        if records.insert(remote_id.clone(), key.open(&remote_id, &sealed)?).is_some() {
            return Err(VaultError::SerializationError("Duplicate record in vault restore".into()));
        }
    }
    Ok(records)
}

fn rebuild_restore(
    key: &RecordKey, device: &str, active: &[u8], historical: &[u8], seen: i64,
) -> Result<Vec<u8>, VaultError> {
    let (rows, active) = open(key, active)?;
    let (_, historical) = open(key, historical)?;
    if active.counter < seen || historical.counter > active.counter {
        return Err(VaultError::SyncError("The server returned vault revisions in an unexpected order.".into()));
    }
    let exhausted = || VaultError::SyncError("The vault revision counter is exhausted.".into());
    let counter = active.counter.checked_add(1).ok_or_else(exhausted)?;
    let mut desired = restore_records(key, historical)?;
    let current = restore_records(key, active)?;
    let mut records = Vec::with_capacity(current.len().max(desired.len()));
    for (id, record) in current {
        let previous = desired.remove(&id);
        let row = previous.as_ref().and_then(|record| record.row.clone());
        let version = record.version.max(previous.as_ref().map_or(0, |record| record.version));
        let record = if row == record.row {
            record
        } else {
            Record { row, version: version.checked_add(1).ok_or_else(exhausted)?.max(sync_engine::now_ms()), device: device.into(), ..record }
        };
        records.push((id, BASE64.encode(key.seal(&record)?)));
    }
    for (id, mut record) in desired {
        if record.row.is_some() {
            record.version = record.version.checked_add(1).ok_or_else(exhausted)?.max(sync_engine::now_ms());
            record.device = device.into();
            records.push((id, BASE64.encode(key.seal(&record)?)));
        }
    }
    seal(key, &rows, &Body { counter, restore_counter: Some(counter), records })
}

/// Last account ETag successfully merged into this local vault.
pub(super) const STATE_ACCOUNT_ETAG: &str = "account_etag";

/// Sync a vault with the file in `store`.
pub async fn sync(target: &Target, local: &Connection, store: &mut Store) -> Result<Report, VaultError> {
    let mut report = Report::default();
    let organization = matches!(&target.backend, sync_engine::Backend::Account(account) if account.organization.is_some());
    if let Store::Account(account) = store {
        account.key_epoch = sync_local::state(local, sync_local::KEY_EPOCH_STATE)
            .await?.and_then(|value| value.parse().ok()).unwrap_or(0);
    }
    let read_only = if organization {
        let mut roles = local.query("SELECT role FROM organization_vault_access WHERE singleton = 1", ()).await?;
        let role = roles.next().await?
            .ok_or_else(|| VaultError::AccessDenied("Open the organization vault from Settings → Account".into()))?
            .get::<String>(0)?;
        let pending = sync_local::state(local, sync_local::ROTATION_PENDING_STATE).await?;
        role == "viewer" || pending.as_deref() == Some("1")
    } else {
        false
    };
    sync_local::set_state(local, sync_engine::STATE_FORMAT, "file").await?;
    // Copies that hold exactly what their original holds (made by older
    // versions when every item was written again on two devices) go; their
    // removal is sent with this sync.
    if !read_only {
        if let Err(e) = sync_engine::remove_identical_conflict_copies(local, &target.master).await {
            tracing::warn!(vault = %target.vault_id, "Could not check conflict copies: {}", e);
        }
    }
    for attempt in 0..ATTEMPTS {
        use super::sync_account_store::BundleDownload;

        let seen = counter_seen(local).await?;
        let downloaded = match store {
            Store::Account(account) => {
                let cached = if attempt == 0 && sync_local::dirty_count(local).await? == 0 {
                    sync_local::state(local, STATE_ACCOUNT_ETAG).await?
                } else {
                    None
                };
                match account.download(cached.as_deref()).await? {
                    BundleDownload::Current(bundle) => bundle,
                    BundleDownload::Unchanged => {
                        report.applied_revision = cached;
                        return Ok(report);
                    }
                    // A vault this device has read before does not vanish on
                    // a bare 404: that is a proxy or a server being set up,
                    // and taking it as gone would count every item as a
                    // change of this device.
                    BundleDownload::NotFoundUnconfirmed if seen > 0 => {
                        return Err(VaultError::SyncError(
                            "The sync server answered \"not found\" for this vault without saying the vault is gone. Check the server's address and reverse proxy; nothing was changed.".into(),
                        ));
                    }
                    BundleDownload::NotFoundUnconfirmed => None,
                }
            }
            _ => store.get().await?,
        };
        // A crash or error during the merge can leave some local state
        // advanced. Only a fully applied revision can qualify for a 304.
        if attempt == 0 && matches!(store, Store::Account(_)) {
            sync_local::clear_state(local, STATE_ACCOUNT_ETAG).await?;
        }
        let (rows, body, revision) = match downloaded {
            Some((data, revision)) => {
                let (rows, body) = open(&target.key, &data)?;
                if organization && !matches!(
                    rows.0.get(1),
                    Some(Value::Text(name)) if crate::vault::manager::valid_organization_vault_name(name)
                ) {
                    return Err(VaultError::SyncError("Invalid organization vault name".into()));
                }
                (rows, body, Some(revision))
            }
            None if read_only => return Err(VaultError::AccessDenied("This organization vault is unavailable".into())),
            None => {
                // Nothing there yet (or no longer): set it up from here.
                if seen > 0 {
                    tracing::warn!(vault = %target.vault_id, "The vault file is gone from its sync location; writing it again");
                }
                sync_local::mark_all_dirty(local).await?;
                (sync_engine::turso::read_header(local).await?, Body::default(), None)
            }
        };
        if revision.is_some() {
            mirror_header(local, &rows.0, &rows.1).await?;
        }

        // An older file than one read before: a backup put back, or a store
        // that lags. Nothing missing from it is taken as deleted, and all
        // this device holds is written back.
        let rolled_back = revision.is_some() && body.counter < seen;
        if rolled_back {
            tracing::warn!(vault = %target.vault_id, "The sync location holds an older vault file than this device has read; writing it again");
            if !read_only {
                sync_local::mark_all_dirty(local).await?;
            }
        }

        let mut entries: BTreeMap<String, Vec<u8>> = BTreeMap::new();
        let mut tombstones: BTreeMap<String, i64> = BTreeMap::new();
        let mut records = Vec::new();
        let mut unreadable = false;
        for (remote_id, sealed) in &body.records {
            let Ok(sealed) = BASE64.decode(sealed) else {
                unreadable = true;
                continue;
            };
            match target.key.open(remote_id, &sealed) {
                Ok(record) => {
                    if record.row.is_none() {
                        tombstones.insert(remote_id.clone(), record.version);
                    }
                    records.push(record);
                }
                // Kept as it is: one record that does not open must not stop
                // the rest, nor be lost for a device that can open it.
                Err(e) => {
                    unreadable = true;
                    tracing::error!(vault = %target.vault_id, "Skipping a record: {}", e);
                }
            }
            entries.insert(remote_id.clone(), sealed);
        }
        let local_restore = sync_local::state(local, STATE_RESTORE_COUNTER).await?
            .and_then(|value| value.parse::<i64>().ok()).unwrap_or(0);
        let full = revision.is_some() && !rolled_back;
        let merged = if let Some(marker) = body.restore_counter.filter(|&marker|
            full && matches!(store, Store::Account(_)) && marker > local_restore && marker <= body.counter
        ) {
            if unreadable {
                return Err(VaultError::DecryptionError("Could not verify every record in the restored vault.".into()));
            }
            let tx = local.transaction_with_behavior(libsql::TransactionBehavior::Immediate).await?;
            let merged = sync_engine::merge_records(target, &tx, records, full, true).await?;
            sync_local::set_state(&tx, STATE_RESTORE_COUNTER, &marker.to_string()).await?;
            sync_local::set_state(&tx, STATE_COUNTER, &body.counter.to_string()).await?;
            tx.commit().await?;
            merged
        } else {
            merge(target, local, records, full).await?
        };
        report.pulled += merged.pulled;
        report.conflicts += merged.conflicts;

        let out = if read_only { Vec::new() } else { outgoing(target, local).await? };
        if read_only || (out.is_empty() && revision.is_some()) {
            sync_local::set_state(local, STATE_COUNTER, &body.counter.max(seen).to_string()).await?;
            if !unreadable && !rolled_back && matches!(store, Store::Account(_)) {
                report.applied_revision = revision;
            }
            return Ok(report);
        }
        for (_, record) in &out {
            let remote_id = target.key.remote_id(&record.id);
            entries.insert(remote_id.clone(), target.key.seal(record)?);
            match record.row {
                None => tombstones.insert(remote_id, record.version),
                Some(_) => tombstones.remove(&remote_id),
            };
        }
        let horizon = sync_engine::now_ms() - TOMBSTONE_MS;
        entries.retain(|id, _| tombstones.get(id).is_none_or(|v| *v >= horizon));

        let counter = body.counter.max(seen) + 1;
        let new_body = Body {
            counter,
            // A replayed server bundle must not erase a restore this device
            // already applied when it republishes its current state.
            restore_counter: body.restore_counter
                .filter(|&marker| marker >= local_restore && marker <= body.counter)
                .or_else(|| (local_restore > 0).then_some(local_restore)),
            records: entries.into_iter().map(|(id, sealed)| (id, BASE64.encode(sealed))).collect(),
        };
        let data = seal(&target.key, &sync_engine::turso::read_header(local).await?, &new_body)?;
        if store.put(&data, revision.as_deref()).await? {
            sent(local, &out).await?;
            sync_local::set_state(local, STATE_COUNTER, &counter.to_string()).await?;
            report.pushed += out.len();
            if !unreadable && matches!(store, Store::Account(_)) {
                // Account bundle ETags are the SHA-256 of the uploaded bytes.
                report.applied_revision = Some(format!("\"{}\"", super::sync_store::revision_of(&data)));
            }
            return Ok(report);
        }
        // Another device wrote first: read its file and merge again.
    }
    Err(VaultError::SyncError("other devices kept changing the vault; try again".into()))
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::vault::types::Dek;

    fn key(vault: &str) -> RecordKey {
        RecordKey::derive(&Dek::from_fn(|k| k.fill(3)), vault).unwrap()
    }

    fn rows(vault: &str) -> HeaderRows {
        (
            vec![
                Value::Text(vault.into()),
                Value::Text("__personal__".into()),
                Value::Blob(vec![1; 32]),
                Value::Text("me".into()),
                Value::Integer(5),
                Value::Text("\"Private\"".into()),
                Value::Text("{}".into()),
            ],
            vec![],
        )
    }

    fn record(id: &str, name: Option<&str>, version: i64) -> Record {
        Record {
            id: id.into(), version, device: "source".into(),
            row: name.map(|name| sync_local::Row {
                id: id.into(), name: name.into(), category: "credential".into(),
                nonce: vec![0; 24], ciphertext: vec![1], wrapped_dek: "{}".into(),
                created_at: 1, updated_at: 2,
            }),
        }
    }

    fn bundle(key: &RecordKey, counter: i64, records: &[Record]) -> Vec<u8> {
        let records = records.iter().map(|record| {
            (key.remote_id(&record.id), BASE64.encode(key.seal(record).unwrap()))
        }).collect();
        seal(key, &rows(key.vault_id()), &Body { counter, restore_counter: None, records }).unwrap()
    }

    #[test]
    fn restore_reauthors_historical_records_without_replaying_the_old_revision() {
        let k = key("personal");
        let original = bundle(&k, 2, &[record("edited", Some("old"), 10), record("lost", Some("lost"), 12)]);
        let active = bundle(&k, 5, &[record("edited", Some("new"), 50), record("added", Some("new"), 51)]);
        let restored = rebuild_restore(&k, "restoring", &active, &original, 5).unwrap();
        let (_, body) = open(&k, &restored).unwrap();
        assert_eq!(body.counter, 6);
        assert_eq!(body.restore_counter, Some(6));
        let records = restore_records(&k, body).unwrap();
        let edited = &records[&k.remote_id("edited")];
        assert_eq!(edited.row.as_ref().unwrap().name, "old");
        assert!(edited.version > 50);
        let removed = &records[&k.remote_id("added")];
        assert!(removed.row.is_none() && removed.version > 51);
        assert_eq!(records[&k.remote_id("lost")].row.as_ref().unwrap().name, "lost");
        assert!(rebuild_restore(&k, "restoring", &active, &original, 6).is_err());
        assert!(rebuild_restore(&k, "restoring", &original, &active, 0).is_err());
        let foreign = bundle(&key("foreign"), 1, &[]);
        assert!(rebuild_restore(&k, "restoring", &active, &foreign, 5).is_err());
    }

    /// The web app keeps only the master password's copy of the identity
    /// key, as this app stores it, and opens it with its own reader.
    #[test]
    fn the_web_apps_reader_unlocks_with_the_master_password() {
        use crate::vault::manager::{derive_kek_from_password, encrypt_with_password};
        use base64::{engine::general_purpose::STANDARD as B64, Engine};
        // Random test values, so no fixed key material sits in the source.
        let salt: [u8; 32] = rand::random();
        let secret: [u8; 32] = rand::random();
        let password = format!("correct horse {}", rand::random::<u64>());
        let wrong = format!("{password}!");
        let kek = derive_kek_from_password(password.as_bytes(), &salt).unwrap();
        let (encrypted_key, nonce) = encrypt_with_password(&kek, &secret).unwrap();
        let public = B64.encode(x25519_dalek::PublicKey::from(&x25519_dalek::StaticSecret::from(secret)).as_bytes());
        let salt = B64.encode(salt);
        let unlock = |password: &str| {
            reachercm_vault_reader::Identity::unlock("me", &salt, &encrypted_key, &nonce, &public, password)
        };
        assert_eq!(unlock(&password).unwrap().public_key(), *x25519_dalek::PublicKey::from(&x25519_dalek::StaticSecret::from(secret)).as_bytes());
        assert_eq!(unlock(&wrong).err(), Some(reachercm_vault_reader::Error::WrongPassword));
    }

    /// The web app opens bundles with its own reader (crates/vault-reader):
    /// a bundle this app writes must open there, as its owner and as a
    /// member, with every live item decrypted and deleted ones left out.
    #[test]
    fn the_web_apps_reader_opens_what_this_app_writes() {
        use crate::vault::crypto::{encrypt_secret, generate_dek, wrap_dek, wrap_dek_with_key};
        use reachercm_vault_reader as reader;
        use x25519_dalek::{PublicKey, StaticSecret};

        let random = rand::random::<[u8; 32]>;
        let (owner_secret, owner_salt) = (random(), random());
        let (member_secret, member_salt) = (random(), random());
        let master = generate_dek();
        let kek = crate::vault::manager::derive_kek_from_secret_key(&owner_secret, &owner_salt).unwrap();
        let owner_wrapped = serde_json::to_string(&wrap_dek(&kek, &master).unwrap()).unwrap();
        // A member's copy, as an invite writes it.
        let member_public = PublicKey::from(&StaticSecret::from(member_secret));
        let shared = StaticSecret::from(owner_secret).diffie_hellman(&member_public);
        // Overwritten by HKDF; random start so no fixed value looks like a key.
        let mut wrapping: [u8; 32] = random();
        hkdf::Hkdf::<Sha256>::new(None, shared.as_bytes()).expand(b"vault-member-dek", &mut wrapping).unwrap();
        let member_wrapped = serde_json::to_string(&wrap_dek_with_key(&wrapping, &master).unwrap()).unwrap();
        let owner_public = BASE64.encode(PublicKey::from(&StaticSecret::from(owner_secret)).as_bytes());

        let vault = "11111111-2222-3333-4444-555555555555";
        let rows: HeaderRows = (
            vec![
                Value::Text(vault.into()),
                Value::Text("Team".into()),
                Value::Blob(vec![1; 32]),
                Value::Text("owner-uuid".into()),
                Value::Integer(5),
                Value::Text("\"Shared\"".into()),
                Value::Text(owner_wrapped),
            ],
            vec![vec![
                Value::Text("member-uuid".into()),
                Value::Blob(member_public.as_bytes().to_vec()),
                Value::Text(member_wrapped),
                Value::Text("member".into()),
                Value::Integer(6),
                Value::Text(owner_public),
            ]],
        );
        let key = RecordKey::derive(&master, vault).unwrap();
        let session = br#"{"name":"web","host":"10.0.0.5","port":22}"#;
        let payload = encrypt_secret(&master, session).unwrap();
        let live = Record {
            id: "s1".into(), version: 10, device: "laptop".into(),
            row: Some(sync_local::Row {
                id: "s1".into(), name: "web".into(), category: "session".into(),
                nonce: payload.nonce.to_vec(), ciphertext: payload.ciphertext.clone(),
                wrapped_dek: serde_json::to_string(&payload.wrapped_dek).unwrap(), created_at: 1, updated_at: 2,
            }),
        };
        let gone = Record { id: "s2".into(), version: 11, device: "laptop".into(), row: None };
        let records = [live, gone].iter().map(|r| (key.remote_id(&r.id), BASE64.encode(key.seal(r).unwrap()))).collect();
        let data = seal(&key, &rows, &Body { counter: 4, restore_counter: None, records }).unwrap();
        // REACHERCM_WRITE_READER_FIXTURE=1 refreshes the reader's own fixture
        // (its tests and the web app's check open it without this app).
        if std::env::var_os("REACHERCM_WRITE_READER_FIXTURE").is_some() {
            let fixture = serde_json::json!({
                "bundle": BASE64.encode(&data),
                "owner": { "user_uuid": "owner-uuid", "salt": BASE64.encode(owner_salt), "secret": BASE64.encode(owner_secret) },
                "member": { "user_uuid": "member-uuid", "salt": BASE64.encode(member_salt), "secret": BASE64.encode(member_secret) },
                "session": std::str::from_utf8(session).unwrap(),
            });
            let path = concat!(env!("CARGO_MANIFEST_DIR"), "/crates/vault-reader/tests/fixture.json");
            std::fs::write(path, serde_json::to_vec_pretty(&fixture).unwrap()).unwrap();
        }

        for (uuid, secret, salt) in [("owner-uuid", owner_secret, owner_salt), ("member-uuid", member_secret, member_salt)] {
            let opened = reader::open(&data, &reader::Identity::new(uuid, salt, secret)).unwrap();
            assert_eq!(opened.info.id, vault);
            assert_eq!(opened.info.name, "Team");
            assert_eq!(opened.counter, 4);
            assert_eq!(opened.items.len(), 1, "the deleted record is left out");
            let item = &opened.items[0];
            assert_eq!((item.id.as_str(), item.name.as_str(), item.category.as_str()), ("s1", "web", "session"));
            assert_eq!(item.data.as_slice(), session);
        }
        assert_eq!(reader::open(&data, &reader::Identity::new("stranger", random(), random())).unwrap_err(), reader::Error::NotMember);
        assert!(reader::open(&data, &reader::Identity::new("owner-uuid", owner_salt, random())).is_err(), "another identity's key");
        let mut file: serde_json::Value = serde_json::from_slice(&data).unwrap();
        file["header"][1] = serde_json::json!({ "t": "renamed" });
        assert!(reader::open(&serde_json::to_vec(&file).unwrap(), &reader::Identity::new("owner-uuid", owner_salt, owner_secret)).is_err());
    }

    /// The web app writes changes with its reader (crates/vault-reader):
    /// this app must read them back as ordinary records, newer than what
    /// was there, with every untouched record kept as it was.
    #[test]
    fn this_app_reads_what_the_web_app_writes() {
        use crate::vault::crypto::{decrypt_secret, encrypt_secret, generate_dek, wrap_dek};
        use crate::vault::types::{EncryptedPayload, WrappedDek};
        use reachercm_vault_reader as reader;
        use secrecy::ExposeSecret;

        let random = rand::random::<[u8; 32]>;
        let (secret, salt) = (random(), random());
        let master = generate_dek();
        let kek = crate::vault::manager::derive_kek_from_secret_key(&secret, &salt).unwrap();
        let vault = "22222222-3333-4444-5555-666666666666";
        let rows: HeaderRows = (
            vec![
                Value::Text(vault.into()),
                Value::Text("Mine".into()),
                Value::Blob(vec![1; 32]),
                Value::Text("me".into()),
                Value::Integer(5),
                Value::Text("\"Private\"".into()),
                Value::Text(serde_json::to_string(&wrap_dek(&kek, &master).unwrap()).unwrap()),
            ],
            vec![],
        );
        let key = RecordKey::derive(&master, vault).unwrap();
        let record = |id: &str, version: i64, data: &[u8]| {
            let payload = encrypt_secret(&master, data).unwrap();
            Record {
                id: id.into(), version, device: "laptop".into(),
                row: Some(sync_local::Row {
                    id: id.into(), name: id.into(), category: "session".into(),
                    nonce: payload.nonce.to_vec(), ciphertext: payload.ciphertext,
                    wrapped_dek: serde_json::to_string(&payload.wrapped_dek).unwrap(), created_at: 7, updated_at: 8,
                }),
            }
        };
        let kept = record("kept", 5, b"{}");
        let changed = record("changed", 2_000_000_000_000, b"{}");
        let records = [&kept, &changed].iter().map(|r| (key.remote_id(&r.id), BASE64.encode(key.seal(r).unwrap()))).collect();
        let data = seal(&key, &rows, &Body { counter: 9, restore_counter: Some(3), records }).unwrap();

        let session = br#"{"id":"changed","name":"from the web"}"#;
        let edited = reader::edit::edit(
            &data,
            &reader::Identity::new("me", salt, secret),
            &[
                reader::edit::Change { id: "changed", name: "from the web", category: "session", data: Some(session) },
                reader::edit::Change { id: "new", name: "new", category: "folder", data: Some(b"{}") },
            ],
            "web-1",
            1_000,
        )
        .unwrap();
        let (back, body) = open(&key, &edited).unwrap();
        assert_eq!(back, rows);
        assert_eq!((body.counter, body.restore_counter), (10, Some(3)));
        let records: BTreeMap<String, Record> = body.records.iter()
            .map(|(id, sealed)| (id.clone(), key.open(id, &BASE64.decode(sealed).unwrap()).unwrap()))
            .collect();
        assert_eq!(records.len(), 3);
        assert_eq!(records[&key.remote_id("kept")], kept, "untouched");
        let got = &records[&key.remote_id("changed")];
        assert!(got.newer_than(changed.version, &changed.device), "a clock behind the record still wins");
        assert_eq!(got.device, "web-1");
        let row = got.row.as_ref().unwrap();
        assert_eq!((row.name.as_str(), row.created_at), ("from the web", 7));
        let payload = EncryptedPayload {
            nonce: row.nonce.as_slice().try_into().unwrap(),
            ciphertext: row.ciphertext.clone(),
            wrapped_dek: serde_json::from_str::<WrappedDek>(&row.wrapped_dek).unwrap(),
        };
        assert_eq!(decrypt_secret(&master, &payload).unwrap().expose_secret().as_slice(), session);
        assert_eq!(records[&key.remote_id("new")].row.as_ref().unwrap().category, "folder");
    }

    #[test]
    fn a_file_opens_with_its_key_and_header_only() {
        let k = key("v1");
        let body = Body { counter: 3, restore_counter: None, records: vec![("r".into(), "AAAA".into())] };
        let data = seal(&k, &rows("v1"), &body).unwrap();
        let (back, opened) = open(&k, &data).unwrap();
        assert_eq!(back, rows("v1"));
        assert_eq!(opened.counter, 3);
        assert_eq!(read_header(&data).unwrap(), rows("v1"));

        assert!(open(&key("v2"), &data).is_err(), "another vault's key");
        let mut file: serde_json::Value = serde_json::from_slice(&data).unwrap();
        file["header"][1] = serde_json::json!({ "t": "renamed" });
        assert!(open(&k, &serde_json::to_vec(&file).unwrap()).is_err(), "a header changed by someone else");
    }
}
