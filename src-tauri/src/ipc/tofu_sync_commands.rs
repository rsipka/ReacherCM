//! Keeping an OpenTofu/Terraform project's files in the vault, the same
//! way as an Ansible project's (see `ansible::sync`). State files and the
//! saved plan are never among them: `tofu::project::list_project_files`
//! leaves them out.

use tauri::State;

use crate::ansible::sync::SyncKind;
use crate::devops::{self, Tool};
use crate::ipc::ansible_sync_commands::{self as files, FileDiff, SyncReport};
use crate::state::AppState;
use crate::tofu::types::TofuProject;

async fn recorded_path(state: &AppState, project_id: &str) -> Result<String, String> {
    let store = crate::devops_projects::ProjectStore::open(&state.vault_manager, crate::vault::manager::TOFU_PROJECTS_VAULT, "tofu_project").await?;
    Ok(store.get::<TofuProject>(project_id).await?.path)
}

#[tauri::command]
pub async fn tofu_sync_status(state: State<'_, AppState>, project_id: String) -> Result<SyncReport, String> {
    devops::require(Tool::Tofu)?;
    let recorded = recorded_path(&state, &project_id).await?;
    files::status_for(&state, SyncKind::Tofu, &project_id, &recorded).await
}

#[tauri::command]
pub async fn tofu_sync_save(state: State<'_, AppState>, project_id: String, paths: Option<Vec<String>>) -> Result<usize, String> {
    devops::require(Tool::Tofu)?;
    let recorded = recorded_path(&state, &project_id).await?;
    files::save_for(&state, SyncKind::Tofu, &project_id, &recorded, paths).await
}

#[tauri::command]
pub async fn tofu_sync_get(state: State<'_, AppState>, project_id: String, paths: Option<Vec<String>>) -> Result<usize, String> {
    devops::require(Tool::Tofu)?;
    let recorded = recorded_path(&state, &project_id).await?;
    files::get_for(&state, SyncKind::Tofu, &project_id, &recorded, paths).await
}

#[tauri::command]
pub async fn tofu_sync_diff(state: State<'_, AppState>, project_id: String, path: String) -> Result<FileDiff, String> {
    devops::require(Tool::Tofu)?;
    let recorded = recorded_path(&state, &project_id).await?;
    files::diff_for(&state, SyncKind::Tofu, &project_id, &recorded, &path).await
}

/// Where the project lives on this computer, for a project made on
/// another one. The folder is created when missing.
#[tauri::command]
pub async fn tofu_set_project_dir(state: State<'_, AppState>, project_id: String, dir: String) -> Result<(), String> {
    devops::require(Tool::Tofu)?;
    let recorded = recorded_path(&state, &project_id).await?;
    files::set_dir_for(SyncKind::Tofu, &project_id, &recorded, dir).await
}

#[tauri::command]
pub async fn tofu_sync_vault_now(state: State<'_, AppState>, app: tauri::AppHandle) -> Result<(), String> {
    devops::require(Tool::Tofu)?;
    files::vault_now(&state, &app).await
}
