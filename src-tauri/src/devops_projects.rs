//! Project records live in the unlocked vault. A store borrows its manager for
//! one IPC operation, so neither records nor access survive a vault transition.
use secrecy::{ExposeSecret, SecretBox};
use serde::{de::DeserializeOwned, Deserialize, Serialize};
use tokio::sync::{Mutex, MutexGuard};

use crate::vault::{SecretCategory, VaultManager, VaultType};

#[derive(Deserialize, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct ProjectSummary {
    pub id: String,
    name: String,
    path: String,
    description: String,
    created_at: String,
    last_opened_at: String,
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    tags: Vec<String>,
}

pub struct ProjectStore<'a> {
    vault: MutexGuard<'a, VaultManager>,
    id: String,
    category: SecretCategory,
}

impl<'a> ProjectStore<'a> {
    pub async fn open(
        vault: &'a Mutex<VaultManager>,
        name: &str,
        category: &str,
    ) -> Result<Self, String> {
        let mut vault = vault.lock().await;
        if vault.is_locked() {
            return Err("Unlock the vault to access projects".into());
        }
        let id = if let Some(id) = vault.get_vault_id_by_name(name) {
            vault
                .open_vault(&id, None, None)
                .await
                .map_err(|e| e.to_string())?;
            vault.unlock_vault(&id).await.map_err(|e| e.to_string())?;
            id
        } else {
            vault
                .create_vault(name, VaultType::Private, None, None)
                .await
                .map_err(|e| e.to_string())?
                .id
        };
        Ok(Self {
            vault,
            id,
            category: SecretCategory::Custom(category.into()),
        })
    }

    pub fn schema_key(&self, project_id: &str) -> (String, String) {
        (self.id.clone(), project_id.to_owned())
    }

    pub async fn list(&self) -> Result<Vec<ProjectSummary>, String> {
        let category = self.category.to_string();
        let records = self
            .vault
            .read_secrets_in(&self.id, &[&category])
            .await
            .map_err(|e| e.to_string())?;
        let mut projects: Vec<ProjectSummary> = records
            .into_iter()
            .filter_map(|(_, bytes)| serde_json::from_slice(bytes.ok()?.expose_secret()).ok())
            .collect();
        projects.sort_by(|a, b| b.last_opened_at.cmp(&a.last_opened_at));
        Ok(projects)
    }

    pub async fn get<P: DeserializeOwned>(&self, id: &str) -> Result<P, String> {
        let bytes = self
            .vault
            .read_secret_in_category(&self.id, id, Some(&self.category.to_string()))
            .await
            .map_err(|e| e.to_string())?;
        serde_json::from_slice(bytes.expose_secret()).map_err(|e| e.to_string())
    }

    pub async fn add(&self, id: &str, name: &str, project: &impl Serialize) -> Result<(), String> {
        let bytes = serde_json::to_vec(project).map_err(|e| e.to_string())?;
        self.vault
            .create_secret_with_id(
                &self.id,
                id,
                name,
                self.category.clone(),
                SecretBox::new(Box::new(bytes)),
            )
            .await
            .map_err(|e| e.to_string())?;
        Ok(())
    }

    /// Callers have read the typed record while holding this same vault guard.
    pub async fn update(&self, id: &str, project: &impl Serialize) -> Result<(), String> {
        let bytes = serde_json::to_vec(project).map_err(|e| e.to_string())?;
        self.vault
            .update_secret(&self.id, id, SecretBox::new(Box::new(bytes)))
            .await
            .map_err(|e| e.to_string())
    }

    /// Every record of this store's category, as raw bytes; records that
    /// cannot be read are left out.
    pub async fn records(&self) -> Result<Vec<(String, Vec<u8>)>, String> {
        let category = self.category.to_string();
        let records = self
            .vault
            .read_secrets_in(&self.id, &[&category])
            .await
            .map_err(|e| e.to_string())?;
        Ok(records
            .into_iter()
            .filter_map(|(meta, bytes)| Some((meta.id, bytes.ok()?.expose_secret().clone())))
            .collect())
    }

    /// Write a record by id, creating it when it is not there yet.
    pub async fn put(&self, id: &str, value: &impl Serialize) -> Result<(), String> {
        let bytes = serde_json::to_vec(value).map_err(|e| e.to_string())?;
        if self.vault.secret_exists(&self.id, id).await {
            self.vault
                .update_secret(&self.id, id, SecretBox::new(Box::new(bytes)))
                .await
                .map_err(|e| e.to_string())
        } else {
            self.vault
                .create_secret_with_id(&self.id, id, id, self.category.clone(), SecretBox::new(Box::new(bytes)))
                .await
                .map_err(|e| e.to_string())
        }
    }

    /// Delete a record by id, whatever it holds.
    pub async fn delete(&self, id: &str) -> Result<(), String> {
        self.vault.delete_secret(&self.id, id).await.map_err(|e| e.to_string())
    }

    pub async fn remove(&self, id: &str) -> Result<(), String> {
        self.get::<ProjectSummary>(id).await?;
        self.vault
            .delete_secret(&self.id, id)
            .await
            .map_err(|e| e.to_string())
    }
}

#[cfg(test)]
#[path = "devops_projects_tests.rs"]
mod tests;
