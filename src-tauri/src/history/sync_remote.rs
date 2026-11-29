//! Authenticated access to the personal vault's terminal history stream.

use reqwest::StatusCode;
use serde::{de::DeserializeOwned, Deserialize, Serialize};

use crate::vault::{sync_account_store::AccountTarget, sync_record::RecordKey};

use super::store::sync::{Deletion, Entry, HistoryCursor};
use super::sync_cipher::{Change, Cipher, Envelope};

const MAX_RECORDS: usize = 64;
const MAX_PAGE_BYTES: usize = 3 << 20;

#[derive(Deserialize)]
struct WirePage {
    cursor: HistoryCursor,
    records: Vec<Envelope>,
    has_more: bool,
}

#[derive(Deserialize)]
struct Cursor {
    cursor: HistoryCursor,
}

#[derive(Serialize)]
struct Upload<'a> {
    cursor: &'a HistoryCursor,
    records: &'a [Envelope],
}

pub(super) enum Pull {
    Page {
        cursor: HistoryCursor,
        entries: Vec<Entry>,
        deletions: Vec<Deletion>,
        has_more: bool,
    },
    ServerReset,
}

pub(super) enum Push {
    Accepted(HistoryCursor),
    Conflict,
}

pub(super) struct Remote {
    target: AccountTarget,
    namespace: String,
    cipher: Cipher,
}

// The background worker will own this adapter only while the current
// account, vault and device-level history opt-in still match.
impl Remote {
    pub(super) fn new(target: AccountTarget, vault_key: &RecordKey) -> Result<Self, String> {
        if target.organization.is_some()
            || uuid::Uuid::parse_str(vault_key.vault_id()).ok() != Some(target.vault_id)
        {
            return Err("Terminal history sync requires the matching personal vault".into());
        }
        let namespace = target.identity();
        let key = vault_key
            .subkey("reach-terminal-history-relay-v1")
            .map_err(|_| "Could not derive the terminal history key")?;
        let cipher = Cipher::new(&key, &target.vault_id.to_string());
        Ok(Self {
            target,
            namespace,
            cipher,
        })
    }

    pub(super) fn namespace(&self) -> &str {
        &self.namespace
    }

    /// Callers can seal once and reuse the exact envelope on retry.
    pub(super) fn seal(&self, change: &Change) -> Result<Envelope, String> {
        self.cipher.seal(change)
    }

    pub(super) async fn pull(&self, after: &HistoryCursor) -> Result<Pull, String> {
        let mut url = self
            .target
            .api(&format!("{}/terminal-history", self.target.vault_path()));
        url.query_pairs_mut()
            .append_pair("after", &after.revision.to_string())
            .append_pair("anchor", &after.anchor);
        let response = self
            .target
            .request(|http| http.get(url.clone()))
            .await
            .map_err(|e| e.to_string())?;
        match response.status() {
            StatusCode::OK => {}
            StatusCode::CONFLICT => return Ok(Pull::ServerReset),
            status => return Err(response_error(status)),
        }
        let page: WirePage = bounded_json(response).await?;
        if !page.cursor.valid()
            || page.cursor.revision < after.revision
            || page.records.len() > MAX_RECORDS
            || (page.cursor.revision == after.revision
                && (page.cursor != *after || !page.records.is_empty()))
            || (page.has_more && page.records.is_empty())
        {
            return Err("Invalid terminal history page from the server".into());
        }
        let mut entries = Vec::new();
        let mut deletions = Vec::new();
        for sealed in &page.records {
            match self.cipher.open(sealed)? {
                Change::Entry(entry) => entries.push(*entry),
                Change::Deletion(deletion) => deletions.push(deletion),
            }
        }
        Ok(Pull::Page {
            cursor: page.cursor,
            entries,
            deletions,
            has_more: page.has_more,
        })
    }

    /// The returned cursor must be saved in the same transaction as the
    /// local acknowledgment of the sent batch.
    pub(super) async fn push(
        &self,
        cursor: &HistoryCursor,
        records: &[Envelope],
    ) -> Result<Push, String> {
        if !cursor.valid() || records.is_empty() || records.len() > MAX_RECORDS {
            return Err("Invalid terminal history upload batch".into());
        }
        let url = self
            .target
            .api(&format!("{}/terminal-history", self.target.vault_path()));
        let upload = Upload { cursor, records };
        let response = self
            .target
            .request(|http| http.post(url.clone()).json(&upload))
            .await
            .map_err(|e| e.to_string())?;
        match response.status() {
            StatusCode::OK => {}
            StatusCode::CONFLICT => return Ok(Push::Conflict),
            status => return Err(response_error(status)),
        }
        let result: Cursor = bounded_json(response).await?;
        if !result.cursor.valid()
            || result.cursor.revision < cursor.revision
            || result.cursor.revision > cursor.revision.saturating_add(records.len() as i64)
            || (result.cursor.revision == cursor.revision && result.cursor != *cursor)
        {
            return Err("Invalid terminal history upload cursor from the server".into());
        }
        Ok(Push::Accepted(result.cursor))
    }
}

fn response_error(status: StatusCode) -> String {
    match status {
        StatusCode::NOT_FOUND => {
            "The sync server has no terminal history endpoint for this personal vault".into()
        }
        StatusCode::PAYLOAD_TOO_LARGE => {
            "The terminal history batch or account storage exceeds the server limit".into()
        }
        _ => format!("Terminal history relay returned HTTP {}", status.as_u16()),
    }
}

async fn bounded_json<T: DeserializeOwned>(mut response: reqwest::Response) -> Result<T, String> {
    if response
        .content_length()
        .is_some_and(|n| n > MAX_PAGE_BYTES as u64)
    {
        return Err("Terminal history response exceeds the size limit".into());
    }
    let mut body = Vec::new();
    while let Some(chunk) = response
        .chunk()
        .await
        .map_err(|_| "Terminal history download was interrupted")?
    {
        if chunk.len() > MAX_PAGE_BYTES - body.len() {
            return Err("Terminal history response exceeds the size limit".into());
        }
        body.extend_from_slice(&chunk);
    }
    serde_json::from_slice(&body).map_err(|_| "Invalid terminal history response".into())
}
