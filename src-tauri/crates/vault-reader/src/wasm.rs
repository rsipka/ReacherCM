//! The browser binding. Secrets stay inside WebAssembly memory: JavaScript
//! gets opaque handles (`WebIdentity`, `ApprovalRequest`), decrypted vault
//! items, and the identity's password-sealed copy, never the identity key.
//! Errors are short codes (`Error::code`) the web app translates.

use wasm_bindgen::prelude::*;
use zeroize::Zeroize;

fn fail(error: crate::Error) -> JsError {
    JsError::new(error.code())
}

#[derive(serde::Serialize)]
struct OpenedItem<'a> {
    id: &'a str,
    name: &'a str,
    category: &'a str,
    created_at: i64,
    updated_at: i64,
    /// The payload as text (sessions are JSON); `None` when it is not UTF-8.
    data: Option<&'a str>,
}

#[derive(serde::Serialize)]
struct Opened<'a> {
    info: &'a crate::VaultInfo,
    counter: i64,
    items: Vec<OpenedItem<'a>>,
}

fn opened(vault: &crate::Vault) -> Result<JsValue, JsError> {
    let opened = Opened {
        info: &vault.info,
        counter: vault.counter,
        items: vault
            .items
            .iter()
            .map(|i| OpenedItem {
                id: &i.id,
                name: &i.name,
                category: &i.category,
                created_at: i.created_at,
                updated_at: i.updated_at,
                data: std::str::from_utf8(&i.data).ok(),
            })
            .collect(),
    };
    serde_wasm_bindgen::to_value(&opened).map_err(|e| JsError::new(&e.to_string()))
}

/// The vault a bundle holds, without a key.
#[wasm_bindgen(js_name = readVaultInfo)]
pub fn read_vault_info(bundle: &[u8]) -> Result<JsValue, JsError> {
    let info = crate::read_info(bundle).map_err(fail)?;
    serde_wasm_bindgen::to_value(&info).map_err(|e| JsError::new(&e.to_string()))
}

/// The account's identity, opened with the master password.
#[wasm_bindgen]
pub struct WebIdentity(crate::Identity);

#[wasm_bindgen]
impl WebIdentity {
    /// Open the master password's copy of the identity key (`encrypted_key`
    /// and `nonce` from the device transfer). Argon2id takes about a second.
    pub fn unlock(
        user_uuid: &str,
        salt: &str,
        encrypted_key: &str,
        nonce: &str,
        public_key: &str,
        password: &str,
    ) -> Result<WebIdentity, JsError> {
        crate::Identity::unlock(user_uuid, salt, encrypted_key, nonce, public_key, password)
            .map(WebIdentity)
            .map_err(fail)
    }

    /// Open a personal or shared vault the identity owns or is a member of.
    #[wasm_bindgen(js_name = openVault)]
    pub fn open_vault(&self, bundle: &[u8]) -> Result<JsValue, JsError> {
        opened(&crate::open(bundle, &self.0).map_err(fail)?)
    }

    /// Open an organization vault, with the access the server lists for it
    /// and the owner key the approving device verified.
    #[wasm_bindgen(js_name = openOrganizationVault)]
    #[allow(clippy::too_many_arguments)]
    pub fn open_organization_vault(
        &self,
        bundle: &[u8],
        organization: &str,
        vault: &str,
        role: &str,
        key_epoch: u32,
        wrapped_key: Option<String>,
        owner: &str,
    ) -> Result<JsValue, JsError> {
        let access = crate::OrganizationAccess {
            organization,
            vault,
            role,
            key_epoch: key_epoch.into(),
            wrapped_key: wrapped_key.as_deref(),
        };
        opened(&crate::open_organization(bundle, &self.0, &access, owner).map_err(fail)?)
    }
}

/// A change from the page: `data` null deletes the item for good.
#[derive(serde::Deserialize)]
struct PageChange {
    id: String,
    name: String,
    category: String,
    data: Option<String>,
}

fn changes(value: JsValue) -> Result<Vec<PageChange>, JsError> {
    serde_wasm_bindgen::from_value(value).map_err(|_| JsError::new("format"))
}

fn borrowed(list: &[PageChange]) -> Vec<crate::edit::Change<'_>> {
    list.iter()
        .map(|c| crate::edit::Change {
            id: &c.id,
            name: &c.name,
            category: &c.category,
            data: c.data.as_deref().map(str::as_bytes),
        })
        .collect()
}

#[wasm_bindgen]
impl WebIdentity {
    /// The bundle with `changes` (`[{id, name, category, data}]`) written
    /// in, for the server to take with `If-Match`. `device` names this
    /// browser in the records; `nowMs` is the time.
    #[wasm_bindgen(js_name = editVault)]
    pub fn edit_vault(&self, bundle: &[u8], changes: JsValue, device: &str, now_ms: f64) -> Result<Vec<u8>, JsError> {
        let mut list = self::changes(changes)?;
        let out = crate::edit::edit(bundle, &self.0, &borrowed(&list), device, now_ms as i64).map_err(fail);
        for c in &mut list {
            if let Some(d) = &mut c.data {
                d.zeroize();
            }
        }
        out
    }

    /// As `editVault`, for an organization vault (the same access as
    /// `openOrganizationVault`). A viewer is refused (`read_only`).
    #[wasm_bindgen(js_name = editOrganizationVault)]
    #[allow(clippy::too_many_arguments)]
    pub fn edit_organization_vault(
        &self,
        bundle: &[u8],
        organization: &str,
        vault: &str,
        role: &str,
        key_epoch: u32,
        wrapped_key: Option<String>,
        owner: &str,
        changes: JsValue,
        device: &str,
        now_ms: f64,
    ) -> Result<Vec<u8>, JsError> {
        let access = crate::OrganizationAccess {
            organization,
            vault,
            role,
            key_epoch: key_epoch.into(),
            wrapped_key: wrapped_key.as_deref(),
        };
        let mut list = self::changes(changes)?;
        let out = crate::edit::edit_organization(bundle, &self.0, &access, owner, &borrowed(&list), device, now_ms as i64)
            .map_err(fail);
        for c in &mut list {
            if let Some(d) = &mut c.data {
                d.zeroize();
            }
        }
        out
    }
}

/// This browser's side of "Approve this device" on a trusted device.
#[wasm_bindgen]
pub struct ApprovalRequest(crate::enrollment::Recipient);

impl Default for ApprovalRequest {
    fn default() -> Self {
        Self::new()
    }
}

#[wasm_bindgen]
impl ApprovalRequest {
    #[wasm_bindgen(constructor)]
    pub fn new() -> ApprovalRequest {
        ApprovalRequest(crate::enrollment::Recipient::new())
    }

    #[wasm_bindgen(js_name = publicKey)]
    pub fn public_key(&self) -> String {
        self.0.public_key()
    }

    pub fn commitment(&self) -> String {
        self.0.commitment()
    }

    /// The 6-digit code to compare with the trusted device.
    pub fn code(
        &self,
        id: &str,
        server: &str,
        username: &str,
        sender_key: &str,
    ) -> Result<String, JsError> {
        self.0.code(id, server, username, sender_key).map_err(fail)
    }

    /// Open the delivered transfer. Returns its JSON without the identity
    /// key: the browser keeps only the copy sealed by the master password,
    /// so an account without a master password is refused (`no_password`).
    pub fn open(
        &self,
        id: &str,
        server: &str,
        username: &str,
        sender_key: &str,
        ciphertext: &str,
    ) -> Result<String, JsError> {
        let payload = self
            .0
            .open(id, server, username, sender_key, ciphertext)
            .map_err(fail)?;
        let mut transfer: serde_json::Value =
            serde_json::from_slice(&payload).map_err(|_| JsError::new("format"))?;
        let identity = transfer
            .get_mut("identity")
            .and_then(|i| i.as_object_mut())
            .ok_or_else(|| JsError::new("format"))?;
        if let Some(serde_json::Value::String(mut secret)) = identity.remove("secret_key") {
            secret.zeroize();
        }
        if identity
            .get("encrypted_key")
            .and_then(|k| k.as_str())
            .is_none_or(str::is_empty)
        {
            return Err(JsError::new("no_password"));
        }
        Ok(transfer.to_string())
    }
}

/// The keys for the account's synced terminal history (the personal vault's).
#[wasm_bindgen]
pub struct WebHistoryKey(crate::history::HistoryKey);

#[wasm_bindgen]
impl WebIdentity {
    /// The history keys of the personal vault in `bundle`.
    #[wasm_bindgen(js_name = historyKey)]
    pub fn history_key(&self, bundle: &[u8], expected: &str) -> Result<WebHistoryKey, JsError> {
        let info = crate::read_info(bundle).map_err(fail)?;
        if info.id != expected || info.vault_type != "Private" {
            return Err(JsError::new("vault mismatch"));
        }
        crate::history::HistoryKey::for_bundle(bundle, &self.0).map(WebHistoryKey).map_err(fail)
    }
}

#[wasm_bindgen]
impl WebHistoryKey {
    #[wasm_bindgen(js_name = sealCommand)]
    pub fn seal_command(&self, value: JsValue) -> Result<JsValue, JsError> {
        let command = serde_wasm_bindgen::from_value(value).map_err(|_| JsError::new("format"))?;
        let record = self.0.seal_command(command).map_err(fail)?;
        serde_wasm_bindgen::to_value(&record).map_err(|_| JsError::new("format"))
    }

    /// Open a page of records (`[{id, run_id, deleted, ciphertext}]`, as the
    /// server lists them): `[{type: "command", ...} | {type: "deleted", kind,
    /// syncId}]`, in the same order. A record that does not open fails all.
    pub fn open(&self, records: JsValue) -> Result<JsValue, JsError> {
        let list: Vec<crate::history::Envelope> = serde_wasm_bindgen::from_value(records).map_err(|_| JsError::new("format"))?;
        let mut out = Vec::with_capacity(list.len());
        for envelope in &list {
            match self.0.open(envelope).map_err(fail)? {
                crate::history::Change::Other => {}
                change => out.push(change),
            }
        }
        serde_wasm_bindgen::to_value(&out).map_err(|e| JsError::new(&e.to_string()))
    }
}
