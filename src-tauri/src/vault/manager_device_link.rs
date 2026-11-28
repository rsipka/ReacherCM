//! Linking a second device to the same vaults.
//!
//! Every vault key is wrapped for one identity: its user id, X25519 key and
//! the salt its key-encryption key is derived with. A device that set up an
//! identity of its own can reach the same sync database but never open the
//! vault in it, so it made one of its own. A link code carries the first
//! device's identity and sync settings to the second, which then opens the
//! very vaults the first one syncs, as another device of the same user.

use super::*;

/// What a link code starts with, so a plain backup key is told apart.
pub const LINK_PREFIX: &str = "reachercm-link1:";
const ACCOUNT_LINK_PREFIX: &str = "reachercm-account-link1:";
const LOCAL_VAULT_BEFORE_LINK: &str = "vault_identity.before-sync-link-local.json";

#[derive(Clone, Serialize, Deserialize)]
struct DeviceLink {
    user_uuid: String,
    salt: String,
    public_key: String,
    secret_key: String,
    /// The master password's copy of the key, so the same password opens
    /// the linked device too. Empty when no password is set.
    #[serde(default)]
    encrypted_key: String,
    #[serde(default)]
    nonce: String,
    personal_sync_url: Option<String>,
    personal_sync_token: Option<String>,
    #[serde(default)]
    internal_vault_ids: HashMap<String, String>,
    /// Only the vaults that sync: a local one has nothing to open elsewhere.
    #[serde(default)]
    user_vaults: Vec<StoredVaultRef>,
}

#[derive(Serialize, Deserialize)]
struct AccountDeviceTransfer {
    identity: DeviceLink,
    organizations: Vec<OrganizationDeviceTransfer>,
}

#[derive(Serialize, Deserialize)]
pub(crate) struct OrganizationDeviceTransfer {
    pub(crate) organization: uuid::Uuid,
    pub(crate) vault: uuid::Uuid,
    pub(crate) owner: String,
}

/// Whether `text` is a link code rather than a plain backup key.
pub fn is_link_code(text: &str) -> bool {
    text.trim().starts_with(LINK_PREFIX) || is_account_link_code(text)
}

pub fn is_account_link_code(text: &str) -> bool {
    text.trim().starts_with(ACCOUNT_LINK_PREFIX)
}

fn is_account_backend(config: Option<&str>) -> bool {
    config.is_some_and(|url| url.starts_with(crate::vault::sync_account_store::PREFIX))
}

fn parse(code: &str) -> Result<DeviceLink, VaultError> {
    use base64::engine::general_purpose::URL_SAFE_NO_PAD;
    let body = code
        .trim()
        .strip_prefix(LINK_PREFIX)
        .or_else(|| code.trim().strip_prefix(ACCOUNT_LINK_PREFIX))
        .ok_or_else(|| VaultError::SerializationError("This is not a device link code".into()))?;
    // A code pasted from a chat may have been wrapped across lines.
    let body: String = body.chars().filter(|c| !c.is_whitespace()).collect();
    let json = URL_SAFE_NO_PAD
        .decode(body)
        .map_err(|_| VaultError::SerializationError("The device link code is incomplete or damaged".into()))?;
    serde_json::from_slice(&json)
        .map_err(|_| VaultError::SerializationError("The device link code is incomplete or damaged".into()))
}

fn validate_identity(link: &DeviceLink) -> Result<zeroize::Zeroizing<[u8; 32]>, VaultError> {
    if uuid::Uuid::parse_str(&link.user_uuid).is_err() || link.user_uuid.len() != 36 {
        return Err(VaultError::SerializationError(
            "Invalid vault identity in device link".into(),
        ));
    }
    let secret = zeroize::Zeroizing::new(
        BASE64
            .decode(&link.secret_key)
            .map_err(|e| VaultError::SerializationError(e.to_string()))?,
    );
    if secret.len() != 32 {
        return Err(VaultError::InvalidKeyLength {
            expected: 32,
            got: secret.len(),
        });
    }
    let mut sk = zeroize::Zeroizing::new([0u8; 32]);
    sk.copy_from_slice(&secret);
    let public = PublicKey::from(&StaticSecret::from(*sk));
    if BASE64.encode(public.as_bytes()) != link.public_key {
        return Err(VaultError::SerializationError(
            "The device link code is incomplete or damaged".into(),
        ));
    }
    Ok(sk)
}

impl VaultManager {
    pub(crate) async fn export_account_device(
        &self,
        account: &crate::ipc::sync_account_commands::AccountView,
    ) -> Result<zeroize::Zeroizing<Vec<u8>>, VaultError> {
        use crate::vault::sync_account_store::AccountTarget;
        let identity = self.identity.as_ref().ok_or(VaultError::Locked)?;
        let user_uuid = self.user_uuid.as_ref().ok_or(VaultError::Locked)?;
        let data = tokio::fs::read(self.app_dir.join("vault_identity.json")).await?;
        let stored: StoredIdentity = serde_json::from_slice(&data)?;
        let personal = self.personal_sync_url.as_deref().zip(self.personal_sync_token.as_deref())
            .and_then(|(config, username)| AccountTarget::parse(config, username).ok())
            .filter(|target| target.organization.is_none() && target.matches_account(&account.server, &account.username));
        let mut organizations = Vec::new();
        for entry in &self.user_vaults {
            let Some((config, username)) = entry.sync_url.as_deref().zip(entry.sync_token.as_deref()) else { continue };
            let Ok(target) = AccountTarget::parse(config, username) else { continue };
            let Some(organization) = target.organization else { continue };
            if target.matches_account(&account.server, &account.username) {
                if let Some(owner) = self.linked_organization_owner(&entry.id).await? {
                    organizations.push(OrganizationDeviceTransfer { organization, vault: target.vault_id, owner });
                }
            }
        }
        if personal.is_none() && organizations.is_empty() {
            return Err(VaultError::DeviceEnrollment("sync_account.link_no_vaults"));
        }
        if let Some(target) = &personal {
            let id = target.vault_id.to_string();
            if self.personal_vault_id().as_deref() != Some(id.as_str()) || self.sync_targets(Some(&id))?.is_empty() {
                return Err(VaultError::Locked);
            }
        }
        let mut transfer = AccountDeviceTransfer {
            identity: DeviceLink {
                user_uuid: user_uuid.clone(),
                salt: stored.salt,
                public_key: BASE64.encode(identity.public_key.as_bytes()),
                secret_key: identity.with_secret(|secret| BASE64.encode(secret.as_bytes())),
                encrypted_key: stored.encrypted_key,
                nonce: stored.nonce,
                personal_sync_url: personal.as_ref().map(AccountTarget::config),
                personal_sync_token: personal.as_ref().map(|_| account.username.clone()),
                internal_vault_ids: personal.as_ref().map(|target|
                    [("__personal__".into(), target.vault_id.to_string())].into_iter().collect()
                ).unwrap_or_default(),
                user_vaults: Vec::new(),
            },
            organizations,
        };
        let encoded = serde_json::to_vec(&transfer);
        zeroize::Zeroize::zeroize(&mut transfer.identity.secret_key);
        Ok(zeroize::Zeroizing::new(encoded?))
    }

    pub(crate) async fn import_account_device(
        &mut self,
        data: &[u8],
        account: &crate::ipc::sync_account_commands::AccountView,
    ) -> Result<(Vec<OrganizationDeviceTransfer>, bool), VaultError> {
        use crate::vault::sync_account_store::AccountTarget;
        let transfer: AccountDeviceTransfer = serde_json::from_slice(data)?;
        let mut link = transfer.identity;
        let secret = validate_identity(&link);
        zeroize::Zeroize::zeroize(&mut link.secret_key);
        let secret = secret?;
        let personal = match (&link.personal_sync_url, &link.personal_sync_token) {
            (Some(config), Some(username)) => {
                let target = AccountTarget::parse(config, username)?;
                if target.organization.is_some() || !target.matches_account(&account.server, &account.username) {
                    return Err(VaultError::DeviceEnrollment("sync_account.link_wrong_account"));
                }
                Some(target.vault_id.to_string())
            }
            (None, None) if link.internal_vault_ids.is_empty() && !transfer.organizations.is_empty() => None,
            _ => return Err(VaultError::DeviceEnrollment("sync_account.link_wrong_account")),
        };
        if self.personal_sync_url.is_some() && self.personal_vault_id() != personal {
            use subtle::ConstantTimeEq;
            let same_identity = self.identity.as_ref().is_some_and(|identity| {
                identity.uuid == link.user_uuid
                    && identity.with_secret(|local| bool::from(local.as_bytes().ct_eq(&*secret)))
            });
            if personal.is_none() && same_identity {
                return Ok((transfer.organizations, false));
            }
            return Err(VaultError::DeviceEnrollment("sync_account.link_existing_provider"));
        }
        if personal.is_some() && self.personal_sync_url.is_none() && !transfer.organizations.is_empty() {
            // A personal server read can fail while organization vaults are healthy.
            // Install the same identity for those vaults and leave personal available for retry.
            if self.link_account_device(link.clone(), &secret, true).await.is_err() {
                link.personal_sync_url = None;
                link.personal_sync_token = None;
                link.internal_vault_ids.clear();
                self.link_account_device(link, &secret, true).await?;
                return Ok((transfer.organizations, true));
            }
        } else {
            self.link_account_device(link, &secret, true).await?;
        }
        Ok((transfer.organizations, false))
    }

    /// A code that links another device to this identity and the vaults it
    /// syncs. It holds the identity's secret key and the sync tokens, so it
    /// is as sensitive as the backup key.
    pub async fn export_device_link(&self) -> Result<String, VaultError> {
        use base64::engine::general_purpose::URL_SAFE_NO_PAD;
        let identity = self.identity.as_ref().ok_or(VaultError::Locked)?;
        let user_uuid = self.user_uuid.clone().ok_or(VaultError::Locked)?;
        let data = tokio::fs::read_to_string(self.app_dir.join("vault_identity.json")).await?;
        let stored: StoredIdentity = serde_json::from_str(&data)?;

        let account = is_account_backend(self.personal_sync_url.as_deref());
        let user_vaults: Vec<StoredVaultRef> = self
            .user_vaults
            .iter()
            .filter(|v| !account && v.sync_url.is_some() && v.sync_token.is_some())
            .map(|entry| StoredVaultRef { managed_grant: None, ..entry.clone() })
            .collect();
        let has_personal = self.personal_sync_url.is_some() && self.personal_sync_token.is_some();
        if !has_personal && user_vaults.is_empty() {
            return Err(VaultError::SyncError(
                "Nothing syncs yet. Turn on sync on this device first, then link the other one.".into(),
            ));
        }
        // Only the synced personal vault exists anywhere but here.
        let internal_vault_ids = match (has_personal, self.internal_vault_ids.get("__personal__")) {
            (true, Some(id)) => self
                .internal_vault_ids
                .iter()
                .filter(|(_, v)| *v == id)
                .map(|(k, v)| (k.clone(), v.clone()))
                .collect(),
            _ => HashMap::new(),
        };

        let link = DeviceLink {
            user_uuid,
            salt: stored.salt,
            public_key: BASE64.encode(identity.public_key.as_bytes()),
            secret_key: identity.with_secret(|s| BASE64.encode(s.as_bytes())),
            encrypted_key: stored.encrypted_key,
            nonce: stored.nonce,
            personal_sync_url: self.personal_sync_url.clone().filter(|_| has_personal),
            personal_sync_token: self.personal_sync_token.clone().filter(|_| has_personal),
            internal_vault_ids,
            user_vaults,
        };
        let json = zeroize::Zeroizing::new(serde_json::to_vec(&link)?);
        let prefix = if account { ACCOUNT_LINK_PREFIX } else { LINK_PREFIX };
        Ok(format!("{}{}", prefix, URL_SAFE_NO_PAD.encode(&*json)))
    }

    /// Make this device another device of the identity in `code` and open
    /// the vaults it syncs. Whatever identity this device had is replaced:
    /// its key stays in the OS keychain and its files stay on disk, but it
    /// no longer opens.
    pub async fn link_device(&mut self, code: &str) -> Result<String, VaultError> {
        let account = is_account_link_code(code);
        let mut link = parse(code)?;
        for vault in &mut link.user_vaults {
            vault.managed_grant = None;
        }
        let sk = validate_identity(&link)?;
        if let Some(url) = link.personal_sync_url.as_deref() {
            crate::vault::sync::check_sync_url(url)?;
        }

        if is_account_backend(link.personal_sync_url.as_deref()) != account {
            return Err(VaultError::SerializationError(
                "Invalid Reacher CM Sync link".into(),
            ));
        }
        if account {
            return self.link_account_device(link, &sk, false).await;
        }

        if let Err(error) = store_key_in_keychain(&link.user_uuid, &sk[..]) {
            tracing::warn!(
                "Linked without the OS keychain ({error}); the master password opens it"
            );
        }

        // Forget the identity this device had.
        self.vaults.clear();
        self.vault_names.clear();
        self.kek = None;
        self.identity = None;
        self.user_uuid = None;
        self.identity_public_key = None;
        self.personal_sync_url = None;
        self.personal_sync_token = None;
        self.internal_vault_ids.clear();
        self.user_vaults.clear();
        self.device_id = None;

        let id = link.user_uuid.clone();
        let stored = self.write_link_identity(link).await?;
        self.open_with_secret_key(stored, &sk[..]).await?;
        self.held = false;
        Ok(id)
    }

    async fn write_link_identity(&self, link: DeviceLink) -> Result<StoredIdentity, VaultError> {
        let path = self.app_dir.join("vault_identity.json");
        // The file never holds a token in the clear: it is written without
        // them, and the unlock below seals them into it.
        let stored = StoredIdentity {
            user_uuid: link.user_uuid.clone(),
            salt: link.salt,
            encrypted_key: link.encrypted_key,
            nonce: link.nonce,
            public_key: link.public_key,
            personal_sync_url: link.personal_sync_url,
            personal_sync_token: None,
            internal_vault_ids: link.internal_vault_ids,
            user_vaults: link
                .user_vaults
                .iter()
                .map(|v| StoredVaultRef {
                    sync_token: None,
                    managed_grant: None,
                    ..v.clone()
                })
                .collect(),
            sealed_tokens: None,
            // This is another device of the same user.
            device_id: None,
        };
        private_fs::private_dir(&self.app_dir)?;
        private_fs::write_async(&path, serde_json::to_string_pretty(&stored)?.into_bytes()).await?;

        Ok(StoredIdentity {
            personal_sync_token: link.personal_sync_token,
            user_vaults: link.user_vaults,
            ..stored
        })
    }

    async fn link_account_device(
        &mut self,
        mut link: DeviceLink,
        secret: &[u8; 32],
        trusted_transfer: bool,
    ) -> Result<String, VaultError> {
        let organization_only = trusted_transfer && link.personal_sync_url.is_none();
        let path = self.app_dir.join("vault_identity.json");
        let prior = match tokio::fs::read(&path).await {
            Ok(data) => Some(data),
            Err(error) if error.kind() == std::io::ErrorKind::NotFound => None,
            Err(error) => return Err(error.into()),
        };
        let previous = prior
            .as_deref()
            .map(serde_json::from_slice::<StoredIdentity>)
            .transpose()?;
        if previous.as_ref().is_some_and(|identity| {
            identity.user_uuid == link.user_uuid
                && !identity.public_key.is_empty()
                && identity.public_key != link.public_key
        }) {
            return Err(VaultError::AccessDenied(
                "The link conflicts with the vault identity already saved on this device".into(),
            ));
        }
        if let Ok(local) = get_key_from_keychain(&link.user_uuid) {
            use subtle::ConstantTimeEq;
            let local = zeroize::Zeroizing::new(local);
            if !bool::from(local.as_slice().ct_eq(secret)) {
                return Err(VaultError::AccessDenied(
                    "The link conflicts with a vault key already saved on this device".into(),
                ));
            }
        }
        if organization_only {
            if !link.user_vaults.is_empty() {
                return Err(VaultError::DeviceEnrollment("sync_account.link_wrong_account"));
            }
            if let Some(stored) = previous.as_ref().filter(|stored| stored.user_uuid == link.user_uuid) {
                link.internal_vault_ids.clone_from(&stored.internal_vault_ids);
            }
        } else {
            self.prepare_account_link(&link, secret).await?;
        }
        if trusted_transfer && self.user_uuid.as_ref() == Some(&link.user_uuid) && !self.is_locked() {
            link.user_vaults.clone_from(&self.user_vaults);
        }
        if let (Some(data), Some(identity)) = (&prior, &previous) {
            let recovery = self.app_dir.join(LOCAL_VAULT_BEFORE_LINK);
            if !is_account_backend(identity.personal_sync_url.as_deref())
                && (!trusted_transfer || !recovery.is_file())
            {
                private_fs::write_async(&recovery, data.clone()).await?;
            }
            self.archive_account_link_identity(data).await?;
        }

        if let Err(error) = store_key_in_keychain(&link.user_uuid, secret) {
            if link.encrypted_key.is_empty() {
                return Err(error);
            }
            tracing::warn!(
                "Linked without the OS keychain ({error}); the master password opens it"
            );
        }

        // Keep the active manager intact until the staged identity opens.
        // Legacy links also wait for the initial sync before switching.
        let id = link.user_uuid.clone();
        let stored = self.write_link_identity(link).await?;
        let mut staged = Self::new(self.app_dir.clone());
        let opened = async {
            staged.open_with_secret_key(stored, secret).await?;
            staged.save_identity_current().await?;
            if organization_only {
                return Ok(None);
            }
            let vault = staged
                .internal_vault_ids
                .get("__personal__")
                .ok_or(VaultError::Locked)?;
            let target = staged
                .sync_targets(Some(vault))?
                .pop()
                .ok_or(VaultError::Locked)?;
            if trusted_transfer {
                if previous.as_ref().and_then(|stored| stored.personal_sync_url.as_deref())
                    .is_some_and(|config| !is_account_backend(Some(config)))
                {
                    // This account already has a verified copy of the vault.
                    // Pull it in full and offer only this device’s pending
                    // edits, including deletions. Old cached rows are not edits.
                    let local = sync_engine::open_local(&target.local_path).await?;
                    let tx = local.transaction_with_behavior(libsql::TransactionBehavior::Immediate).await?;
                    sync_local::reset(&tx).await?;
                    sync_local::set_state(&tx, sync_engine::STATE_BACKEND, &target.backend.identity()).await?;
                    tx.commit().await?;
                }
                return Ok(None);
            }
            let report = sync_engine::sync(&target).await?;
            Ok::<_, VaultError>(Some((target, report)))
        }
        .await;
        match opened {
            Ok(receipt) => {
                *self = staged;
                if let Some((target, report)) = receipt {
                    sync_engine::report_applied(&target, report).await;
                }
                Ok(id)
            }
            Err(error) => {
                if let Some(prior) = prior {
                    private_fs::write_async(&path, prior).await?;
                } else {
                    tokio::fs::remove_file(&path).await?;
                }
                Err(error)
            }
        }
    }

    async fn archive_account_link_identity(&self, data: &[u8]) -> Result<(), VaultError> {
        let backup = self.app_dir.join(format!(
            "vault_identity.before-sync-link-{}.json",
            uuid::Uuid::new_v4()
        ));
        private_fs::write_async(&backup, data.to_vec()).await?;
        Ok(())
    }

    pub(crate) fn local_vault_recovery_available(&self) -> bool {
        let Some(current) = self.user_uuid.as_ref() else { return false };
        let Ok(data) = std::fs::read(self.app_dir.join(LOCAL_VAULT_BEFORE_LINK)) else {
            return false;
        };
        serde_json::from_slice::<StoredIdentity>(&data).is_ok_and(|previous| {
            is_account_backend(self.personal_sync_url.as_deref()) || &previous.user_uuid != current
        })
    }

    pub(crate) async fn restore_local_vault_before_link(&mut self) -> Result<(), VaultError> {
        if self.is_locked() {
            return Err(VaultError::Locked);
        }
        if !self.local_vault_recovery_available() {
            return Err(VaultError::NotFound("local vault recovery copy".into()));
        }
        let previous = tokio::fs::read(self.app_dir.join(LOCAL_VAULT_BEFORE_LINK)).await?;
        let stored: StoredIdentity = serde_json::from_slice(&previous)?;
        if is_account_backend(stored.personal_sync_url.as_deref()) {
            return Err(VaultError::SerializationError(
                "Invalid local vault recovery copy".into(),
            ));
        }
        let path = self.app_dir.join("vault_identity.json");
        let current = tokio::fs::read(&path).await?;
        self.archive_account_link_identity(&current).await?;
        private_fs::write_async(&path, previous).await?;
        *self = Self::new(self.app_dir.clone());
        Ok(())
    }

    async fn prepare_account_link(
        &self,
        link: &DeviceLink,
        secret: &[u8; 32],
    ) -> Result<(), VaultError> {
        use crate::vault::sync_account_store::AccountTarget;
        let invalid =
            || VaultError::SerializationError("Invalid Reacher CM Sync vault link".into());
        if !link.user_vaults.is_empty() {
            return Err(invalid());
        }
        let target = AccountTarget::parse(
            link.personal_sync_url.as_deref().ok_or_else(invalid)?,
            link.personal_sync_token.as_deref().ok_or_else(invalid)?,
        )?;
        let id = target.vault_id.to_string();
        if link.internal_vault_ids.get("__personal__") != Some(&id)
            || link.internal_vault_ids.iter().any(|(name, value)| {
                (name != "__personal__" && !INTERNAL_VAULTS.contains(&name.as_str()))
                    || value != &id
            })
        {
            return Err(invalid());
        }
        let salt: [u8; 32] = BASE64
            .decode(&link.salt)
            .map_err(|_| invalid())?
            .try_into()
            .map_err(|_| invalid())?;
        let (data, _) = target
            .get()
            .await?
            .ok_or_else(|| VaultError::NotFound("personal vault on sync server".into()))?;
        let (header, _) = crate::vault::sync_bundle::read_header(&data)?;
        let (
            libsql::Value::Text(header_id),
            libsql::Value::Text(name),
            libsql::Value::Text(owner),
            libsql::Value::Text(kind),
            libsql::Value::Text(wrapped),
        ) = (&header[0], &header[1], &header[3], &header[5], &header[6])
        else {
            return Err(invalid());
        };
        if header_id != &id
            || name != "__personal__"
            || owner != &link.user_uuid
            || !matches!(serde_json::from_str::<VaultType>(kind)?, VaultType::Private)
        {
            return Err(invalid());
        }
        let kek = derive_kek_from_secret_key(secret, &salt)?;
        let master = unwrap_dek(&kek, &serde_json::from_str::<WrappedDek>(wrapped)?)?;
        let key = sync_record::RecordKey::derive(&master, &id)?;
        let (header, members) = crate::vault::sync_bundle::verify(&key, &data)?;
        let dir = self.app_dir.join("vaults");
        private_fs::private_dir(&dir)?;
        let db = dir.join(format!("{id}.db"));
        if db.exists() {
            let local = create_replica(&db, None).await?;
            let connection = local_connect(&local)?;
            let (local_header, _) = sync_engine::turso::read_header(&connection).await?;
            if local_header[0] != header[0]
                || local_header[3] != header[3]
                || local_header[6] != header[6]
            {
                return Err(VaultError::AccessDenied(
                    "An unrelated local vault already uses this ID".into(),
                ));
            }
        } else {
            Self::write_bootstrap_header(&db, &header, &members).await?;
        }
        Ok(())
    }
}
