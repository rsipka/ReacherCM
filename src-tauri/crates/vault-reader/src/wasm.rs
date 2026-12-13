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
