use super::*;
use crate::ipc::sync_account_commands::{
    AccountView, DeviceVaultPolicy, DeviceVaultState, ManagedVaultRemoval,
};
use crate::vault::sync_account_store::AccountTarget;

pub(super) const SUSPENDED: &str = "The Reacher CM Sync account for this vault is suspended";

const FILE: &str = "vault_access_policy.json";

#[derive(Clone, Deserialize, PartialEq, Eq, Serialize)]
struct AccountScope {
    server: String,
    username: String,
}

impl From<&AccountView> for AccountScope {
    fn from(account: &AccountView) -> Self {
        Self {
            server: account.server.clone(),
            username: account.username.clone(),
        }
    }
}

impl AccountScope {
    fn matches(&self, target: &AccountTarget) -> bool {
        target.matches_account(&self.server, &self.username)
    }
}

#[derive(Clone, Deserialize, Serialize)]
pub(super) struct VaultPolicyState {
    suspended: Vec<AccountScope>,
    allow_removal: Vec<AccountScope>,
    #[serde(default)]
    deny_removal: Vec<AccountScope>,
    // Legacy files only stored an allowlist, so their default stays off.
    #[serde(default)]
    removal_enabled_by_default: bool,
}

impl Default for VaultPolicyState {
    fn default() -> Self {
        Self {
            suspended: Vec::new(),
            allow_removal: Vec::new(),
            deny_removal: Vec::new(),
            removal_enabled_by_default: true,
        }
    }
}

impl VaultPolicyState {
    pub(super) fn load(app_dir: &std::path::Path) -> Self {
        let disabled = || Self {
            removal_enabled_by_default: false,
            ..Self::default()
        };
        match std::fs::read(app_dir.join(FILE)) {
            Ok(bytes) => serde_json::from_slice(&bytes).unwrap_or_else(|_| disabled()),
            Err(error) if error.kind() == std::io::ErrorKind::NotFound => Self::default(),
            Err(_) => disabled(),
        }
    }

    async fn save(&self, app_dir: &std::path::Path) -> Result<(), VaultError> {
        private_fs::private_dir(app_dir)?;
        private_fs::write_async(&app_dir.join(FILE), serde_json::to_vec(self)?).await?;
        Ok(())
    }
}

fn account_target(url: Option<&str>, user: Option<&str>) -> Option<AccountTarget> {
    AccountTarget::parse(url?, user?).ok()
}

impl VaultManager {
    pub(super) fn has_account_vaults(&self) -> bool {
        account_target(
            self.personal_sync_url.as_deref(),
            self.personal_sync_token.as_deref(),
        )
        .is_some()
            || self.user_vaults.iter().any(|entry| {
                account_target(entry.sync_url.as_deref(), entry.sync_token.as_deref()).is_some()
            })
    }

    pub(crate) fn managed_removal_enabled(&self, account: &AccountView) -> bool {
        let scope = AccountScope::from(account);
        !self.vault_policy.deny_removal.contains(&scope)
            && (self.vault_policy.removal_enabled_by_default
                || self.vault_policy.allow_removal.contains(&scope))
    }

    pub(crate) async fn set_managed_removal(
        &mut self,
        account: &AccountView,
        enabled: bool,
    ) -> Result<(), VaultError> {
        let mut next = self.vault_policy.clone();
        let scope = AccountScope::from(account);
        next.allow_removal.retain(|item| item != &scope);
        next.deny_removal.retain(|item| item != &scope);
        if enabled {
            next.allow_removal.push(scope);
        } else {
            next.deny_removal.push(scope);
        }
        next.save(&self.app_dir).await?;
        self.vault_policy = next;
        Ok(())
    }

    fn policy_target(&self, id: &str, vault: &VaultConnection) -> Option<AccountTarget> {
        if vault.sync_url.is_some() {
            return account_target(vault.sync_url.as_deref(), vault.auth_token.as_deref());
        }
        if let Some(entry) = self.user_vaults.iter().find(|entry| entry.id == id) {
            return account_target(entry.sync_url.as_deref(), entry.sync_token.as_deref());
        }
        if self
            .internal_vault_ids
            .get("__personal__")
            .is_some_and(|value| value == id)
        {
            return account_target(
                self.personal_sync_url.as_deref(),
                self.personal_sync_token.as_deref(),
            );
        }
        None
    }

    pub(super) fn account_vault_suspended(&self, id: &str, vault: &VaultConnection) -> bool {
        self.policy_target(id, vault).is_some_and(|target| {
            self.vault_policy
                .suspended
                .iter()
                .any(|scope| scope.matches(&target))
        })
    }

    pub(super) async fn apply_managed_vault_policy(
        &mut self,
        account: &AccountView,
        policy: DeviceVaultPolicy,
    ) -> Vec<String> {
        let scope = AccountScope::from(account);
        let mut changed = Vec::new();
        match policy.state {
            DeviceVaultState::Suspended => {
                if !self.vault_policy.suspended.contains(&scope) {
                    self.vault_policy.suspended.push(scope.clone());
                }
                if let Err(error) = self.vault_policy.save(&self.app_dir).await {
                    tracing::warn!(%error, "Could not persist Sync vault suspension");
                }
                changed = self
                    .vaults
                    .iter()
                    .filter(|(id, vault)| {
                        vault.master_dek.is_some()
                            && self
                                .policy_target(id, vault)
                                .is_some_and(|target| scope.matches(&target))
                    })
                    .map(|(id, _)| id.clone())
                    .collect();
                for id in &changed {
                    self.lock_vault(id);
                }
            }
            DeviceVaultState::Active => {
                let was_suspended = self.vault_policy.suspended.contains(&scope);
                if was_suspended {
                    let mut next = self.vault_policy.clone();
                    next.suspended.retain(|item| item != &scope);
                    if let Err(error) = next.save(&self.app_dir).await {
                        tracing::warn!(%error, "Could not clear persisted Sync vault suspension");
                        return changed;
                    }
                    self.vault_policy = next;
                }
                if self.managed_removal_enabled(account) && !self.is_locked() {
                    for removal in policy.removals {
                        match self.apply_managed_vault_removal(&scope, &removal).await {
                            Ok(true) => changed.push(removal.vault_id.to_string()),
                            Ok(false) => {}
                            Err(error) => {
                                tracing::warn!(%error, "Could not remove a managed vault copy")
                            }
                        }
                    }
                }
                if !self.is_locked() {
                    if account_target(
                        self.personal_sync_url.as_deref(),
                        self.personal_sync_token.as_deref(),
                    )
                    .is_some_and(|target| scope.matches(&target))
                        && self
                            .personal_vault_id()
                            .is_none_or(|id| !self.vaults.contains_key(&id))
                    {
                        if let Err(error) = self.open_internal_vaults().await {
                            tracing::warn!(%error, "Could not reopen the personal Sync vault");
                        }
                    }
                    if was_suspended {
                        let ids: Vec<_> = self
                            .vaults
                            .iter()
                            .filter(|(id, vault)| {
                                self.policy_target(id, vault)
                                    .is_some_and(|target| scope.matches(&target))
                            })
                            .map(|(id, _)| id.clone())
                            .collect();
                        for id in ids {
                            if self.unlock_vault_keys(&id).await.is_ok() {
                                changed.push(id);
                            }
                        }
                    }
                }
            }
            DeviceVaultState::Revoked => {}
        }
        changed
    }

    async fn apply_managed_vault_removal(
        &mut self,
        scope: &AccountScope,
        removal: &ManagedVaultRemoval,
    ) -> Result<bool, VaultError> {
        let id = removal.vault_id.to_string();
        if self.internal_vault_ids.values().any(|value| value == &id) {
            return Ok(false);
        }
        let Some(index) = self.user_vaults.iter().position(|entry| {
            entry.id == id
                && entry.managed_grant == Some(removal.grant_id)
                && account_target(entry.sync_url.as_deref(), entry.sync_token.as_deref())
                    .is_some_and(|target| {
                        scope.matches(&target)
                            && target.vault_id == removal.vault_id
                            && target.organization == Some(removal.organization_id)
                    })
        }) else {
            return Ok(false);
        };
        // An open vault must agree with its persistent reference as well.
        let entry = &self.user_vaults[index];
        if self.vaults.get(&id).is_some_and(|vault| {
            vault.sync_url != entry.sync_url || vault.auth_token != entry.sync_token
        }) {
            return Ok(false);
        }

        self.close_vault(&id).await?;
        let vault_dir = self.app_dir.join("vaults");
        for suffix in [".db", ".db-wal", ".db-shm", ".db-journal", ".cache"] {
            match tokio::fs::remove_file(vault_dir.join(format!("{id}{suffix}"))).await {
                Ok(()) => {}
                Err(error) if error.kind() == std::io::ErrorKind::NotFound => {}
                Err(error) => return Err(error.into()),
            }
        }

        // Keep the reference on a persistence failure so the same instruction
        // can retry after an interrupted deletion.
        let entry = self.user_vaults.remove(index);
        if let Err(error) = self.save_identity_current().await {
            self.user_vaults.insert(index, entry);
            return Err(error);
        }
        Ok(true)
    }
}

#[cfg(test)]
#[path = "manager_managed_access_tests.rs"]
mod tests;
