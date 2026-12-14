use crate::http::SyncJson;
use reqwest::{header, StatusCode};
use serde::Deserialize;
use url::Url;
use uuid::Uuid;

use crate::ipc::sync_account_commands;
use crate::vault::VaultError;

pub(crate) const PREFIX: &str = "reachercm-sync:";
pub(crate) const ORG_PREFIX: &str = "reachercm-org:";
pub(crate) const TRANSFER_TIMEOUT: std::time::Duration = std::time::Duration::from_secs(300);
const MAX_BYTES: usize = 64 << 20;
const HISTORY_HEADER: &str = "X-Reacher-Vault-History";
/// Sent by Reacher CM Sync with a 404 for a vault that has no bundle. A 404
/// without it may come from a reverse proxy or another service at the same
/// address, and says nothing about the vault.
const MISSING_HEADER: &str = "X-Reacher-Vault-Missing";
const RESTORE_REQUEST: &str = "X-Reacher-Vault-Restore-Request";
const ACTIVE_REVISION: &str = "X-Reacher-Vault-Active-Revision";

#[derive(Clone, Debug, PartialEq, Eq, serde::Deserialize, serde::Serialize)]
#[serde(rename_all = "camelCase")]
pub struct RestoreReview {
    pub request: String,
    pub active_revision: String,
    pub snapshot_revision: String,
}

#[derive(Clone)]
pub struct AccountTarget {
    server: Url,
    username: String,
    pub(crate) vault_id: Uuid,
    pub(crate) organization: Option<Uuid>,
    pub(crate) key_epoch: u64,
}

pub(super) enum BundleDownload {
    Current(Option<(Vec<u8>, String)>),
    Unchanged,
    /// A 404 that the Sync server did not mark as a missing vault.
    NotFoundUnconfirmed,
}

fn error(message: &str) -> VaultError {
    VaultError::SyncError(message.to_owned())
}

fn connection_error(key: &str) -> VaultError {
    error(match key {
        "sync_account.error_revoked" => "Sign in to the Reacher CM Sync account for this vault",
        "sync_account.busy" => "The sync account is busy. Try again shortly",
        _ => "Could not reach the Reacher CM Sync server",
    })
}

#[derive(Deserialize)]
struct VaultList {
    vault_ids: Vec<Uuid>,
}

impl AccountTarget {
    pub(crate) fn from_account(
        account: &sync_account_commands::AccountView,
        vault_id: Uuid,
    ) -> Result<Self, VaultError> {
        let server = sync_account_commands::origin(&account.server).map_err(connection_error)?;
        Ok(Self {
            server,
            username: account.username.clone(),
            vault_id,
            organization: None,
            key_epoch: 0,
        })
    }

    pub(crate) fn parse(config: &str, username: &str) -> Result<Self, VaultError> {
        let shared = config.starts_with(ORG_PREFIX);
        let encoded = config
            .strip_prefix(if shared { ORG_PREFIX } else { PREFIX })
            .ok_or_else(|| error("Invalid vault sync server"))?;
        let (base, id) = encoded
            .rsplit_once('/')
            .ok_or_else(|| error("Missing sync vault ID"))?;
        let (origin, organization) = if shared {
            let (origin, org) = base
                .rsplit_once('/')
                .ok_or_else(|| error("Missing organization ID"))?;
            (
                origin,
                Some(Uuid::parse_str(org).map_err(|_| error("Invalid organization ID"))?),
            )
        } else {
            (base, None)
        };
        let server = sync_account_commands::origin(origin).map_err(connection_error)?;
        let vault_id = Uuid::parse_str(id).map_err(|_| error("Invalid sync vault ID"))?;
        if username.is_empty() {
            return Err(error("Missing vault sync account"));
        }
        Ok(Self {
            server,
            username: username.to_owned(),
            vault_id,
            organization,
            key_epoch: 0,
        })
    }

    pub(crate) fn config(&self) -> String {
        match self.organization {
            Some(org) => format!("{ORG_PREFIX}{}{org}/{}", self.server, self.vault_id),
            None => format!("{PREFIX}{}{}", self.server, self.vault_id),
        }
    }

    pub(super) fn account_scope(&self) -> (Url, String) {
        (self.server.clone(), self.username.clone())
    }

    pub(crate) fn matches_account(&self, server: &str, username: &str) -> bool {
        self.server.as_str() == server && self.username == username
    }

    pub(crate) fn identity(&self) -> String {
        format!("{}#{}", self.config(), self.username)
    }

        pub(crate) async fn listed(&self) -> Result<Vec<Uuid>, VaultError> {
        let url = self
            .server
            .join("/api/v1/vaults")
            .map_err(|_| error("Invalid vault sync server"))?;
        let result = sync_account_commands::vault_request(&self.server, &self.username, |http| {
            http.get(url.clone())
        })
        .await
        .map_err(connection_error)?;
        if result.status() != StatusCode::OK {
            return Err(error("The sync server could not list personal vaults"));
        }
        result
            .sync_json::<VaultList>()
            .await
            .map(|list| list.vault_ids)
            .map_err(|_| error("The sync server returned an invalid vault list"))
    }

    pub(crate) fn shared(
        account: &sync_account_commands::AccountView,
        organization: Uuid,
        vault_id: Uuid,
    ) -> Result<Self, VaultError> {
        let mut target = Self::from_account(account, vault_id)?;
        target.organization = Some(organization);
        Ok(target)
    }

    pub(crate) async fn request(
        &self,
        request: impl Fn(&reqwest::Client) -> reqwest::RequestBuilder,
    ) -> Result<reqwest::Response, VaultError> {
        sync_account_commands::vault_request(&self.server, &self.username, request)
            .await
            .map_err(connection_error)
    }

    pub(crate) fn api(&self, path: &str) -> Url {
        let mut url = self.server.clone();
        url.set_path(path);
        url
    }

    pub(crate) fn vault_path(&self) -> String {
        match self.organization {
            Some(org) => format!("/api/v1/organizations/{org}/vaults/{}", self.vault_id),
            None => format!("/api/v1/vaults/{}", self.vault_id),
        }
    }

    fn bundle_url(&self) -> Url {
        self.api(&format!("{}/bundle", self.vault_path()))
    }

    pub(crate) async fn get(&self) -> Result<Option<(Vec<u8>, String)>, VaultError> {
        match self.download(None).await? {
            BundleDownload::Current(download) => Ok(download),
            BundleDownload::NotFoundUnconfirmed => Ok(None),
            BundleDownload::Unchanged => Err(error("Unexpected unchanged vault bundle")),
        }
    }

    pub(super) async fn download(&self, cached: Option<&str>) -> Result<BundleDownload, VaultError> {
        let url = self.bundle_url();
        let response = self.request(|http| {
            let request = http.get(url.clone()).timeout(TRANSFER_TIMEOUT).header(HISTORY_HEADER, "1");
            match cached.filter(|value| valid_revision(value)) {
                Some(value) => request.header(header::IF_NONE_MATCH, value),
                None => request,
            }
        }).await?;
        match response.status() {
            StatusCode::NOT_FOUND if response.headers().get(MISSING_HEADER).is_some_and(|v| v == "1") => {
                return Ok(BundleDownload::Current(None))
            }
            StatusCode::NOT_FOUND => return Ok(BundleDownload::NotFoundUnconfirmed),
            StatusCode::NOT_MODIFIED if cached.is_some_and(valid_revision) => return Ok(BundleDownload::Unchanged),
            StatusCode::OK => {}
            _ => return Err(error("The sync server could not download the vault bundle")),
        }
        let etag = response_revision(response.headers(), header::ETAG.as_str())?;
        Ok(BundleDownload::Current(Some((read_bundle(response).await?, etag))))
    }

    async fn request_restore(&self, method: reqwest::Method) -> Result<Option<reqwest::Response>, VaultError> {
        let url = self.api(&format!("{}/restore", self.vault_path()));
        let response = self.request(|http| {
            let request = http.request(method.clone(), url.clone());
            if method == reqwest::Method::GET { request.timeout(TRANSFER_TIMEOUT) } else { request }
        }).await?;
        match response.status() {
            StatusCode::OK => Ok(Some(response)),
            StatusCode::NOT_FOUND => Ok(None),
            _ => Err(error("The sync server could not check the vault restore request")),
        }
    }

    pub(crate) async fn restore_review(&self) -> Result<Option<RestoreReview>, VaultError> {
        let Some(response) = self.request_restore(reqwest::Method::HEAD).await? else { return Ok(None) };
        read_review(response.headers()).map(Some)
    }

    pub(crate) async fn restore_snapshot(&self, review: &RestoreReview) -> Result<Vec<u8>, VaultError> {
        let response = self.request_restore(reqwest::Method::GET).await?
            .ok_or_else(|| error("The vault restore request changed. Review it again"))?;
        if read_review(response.headers())? != *review {
            return Err(error("The vault restore request changed. Review it again"));
        }
        let data = read_bundle(response).await?;
        if format!("\"{}\"", super::sync_store::revision_of(&data)) != review.snapshot_revision {
            return Err(error("The downloaded vault snapshot did not match the reviewed revision"));
        }
        Ok(data)
    }

    pub(crate) async fn publish_restore(&self, review: &RestoreReview, data: &[u8]) -> Result<(), VaultError> {
        if data.len() > MAX_BYTES || data.is_empty() {
            return Err(error("The restored vault bundle size is invalid"));
        }
        let url = self.api(&format!("{}/restore", self.vault_path()));
        let response = self.request(|http| http.put(url.clone()).timeout(TRANSFER_TIMEOUT)
            .header(header::CONTENT_TYPE, "application/octet-stream")
            .header(header::IF_MATCH, review.active_revision.as_str())
            .header(RESTORE_REQUEST, review.request.as_str())
            .body(data.to_vec())).await?;
        match response.status() {
            StatusCode::NO_CONTENT => Ok(()),
            StatusCode::PRECONDITION_FAILED | StatusCode::NOT_FOUND =>
                Err(error("The vault restore request changed. Review it again")),
            StatusCode::INSUFFICIENT_STORAGE => Err(error("Vault storage quota exceeded. Contact your Sync server administrator.")),
            StatusCode::PAYLOAD_TOO_LARGE => Err(error("The restored vault exceeds the sync server's size limit")),
            _ => Err(error("The sync server could not publish the restored vault")),
        }
    }

    pub(crate) async fn report_applied(&self, revision: &str) {
        let url = self.api(&format!("{}/applied", self.vault_path()));
        let result = self
            .request(|http| http.post(url.clone()).header(header::IF_MATCH, revision))
            .await;
        match result {
            Ok(response)
                if matches!(
                    response.status(),
                    StatusCode::NO_CONTENT
                        | StatusCode::NOT_FOUND
                        | StatusCode::PRECONDITION_FAILED
                ) => {}
            Ok(response) => {
                tracing::debug!(vault = %self.vault_id, status = %response.status(), "Vault receipt was not accepted")
            }
            Err(error) => {
                tracing::debug!(vault = %self.vault_id, %error, "Could not send vault receipt")
            }
        }
    }

    pub(crate) async fn put(
        &self,
        data: &[u8],
        expected: Option<&str>,
    ) -> Result<bool, VaultError> {
        if data.len() > MAX_BYTES || data.is_empty() {
            return Err(error("The vault bundle size is invalid"));
        }
        if expected.is_some_and(|etag| !valid_revision(etag)) {
            return Err(error("Invalid vault revision"));
        }
        let url = self.bundle_url();
        let response = sync_account_commands::vault_request(&self.server, &self.username, |http| {
            let request = http
                .put(url.clone()).timeout(TRANSFER_TIMEOUT)
                .header(header::CONTENT_TYPE, "application/octet-stream")
                .header(HISTORY_HEADER, "1")
                .body(data.to_vec());
            let request = if self.organization.is_some() {
                request.header("X-Reacher-Vault-Key-Epoch", self.key_epoch)
            } else {
                request
            };
            match expected {
                Some(etag) => request.header(header::IF_MATCH, etag),
                None => request.header(header::IF_NONE_MATCH, "*"),
            }
        })
        .await
        .map_err(connection_error)?;
        match response.status() {
            StatusCode::NO_CONTENT => Ok(true),
            StatusCode::PRECONDITION_FAILED => Ok(false),
            StatusCode::CONFLICT if self.organization.is_some() => Err(error(
                "The vault owner must finish key rotation before changes can sync",
            )),
            StatusCode::CONFLICT => Err(error(
                "This sync account already has a different personal vault",
            )),
            StatusCode::LOCKED => Err(error("Review the pending vault restore in Sync & Backup, or cancel it in the portal")),
            StatusCode::FORBIDDEN => Err(error("This vault is read-only for this account")),
            StatusCode::INSUFFICIENT_STORAGE => Err(error("Vault storage quota exceeded. Contact your Sync server administrator.")),
            StatusCode::PAYLOAD_TOO_LARGE => Err(error(
                "The vault bundle exceeds the sync server's size limit",
            )),
            _ => Err(error("The sync server could not write the vault bundle")),
        }
    }
}

fn response_revision(headers: &header::HeaderMap, name: &str) -> Result<String, VaultError> {
    headers.get(name).and_then(|value| value.to_str().ok())
        .filter(|value| valid_revision(value)).map(ToOwned::to_owned)
        .ok_or_else(|| error("The sync server returned an invalid vault revision"))
}

fn read_review(headers: &header::HeaderMap) -> Result<RestoreReview, VaultError> {
    let request = headers.get(RESTORE_REQUEST).and_then(|v| v.to_str().ok())
        .filter(|v| v.len() == 43 && v.bytes().all(|b| b.is_ascii_alphanumeric() || b == b'_' || b == b'-'))
        .ok_or_else(|| error("The sync server returned an invalid vault restore request"))?;
    Ok(RestoreReview {
        request: request.to_owned(),
        active_revision: response_revision(headers, ACTIVE_REVISION)?,
        snapshot_revision: response_revision(headers, header::ETAG.as_str())?,
    })
}

async fn read_bundle(response: reqwest::Response) -> Result<Vec<u8>, VaultError> {
    crate::http::bounded_body(response, MAX_BYTES).await.map_err(error)
}

fn valid_revision(tag: &str) -> bool {
    let bytes = tag.as_bytes();
    bytes.len() == 66
        && bytes[0] == b'"'
        && bytes[65] == b'"'
        && bytes[1..65]
            .iter()
            .all(|b| b.is_ascii_digit() || (b'a'..=b'f').contains(b))
}
