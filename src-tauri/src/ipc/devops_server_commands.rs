//! Runs on a server: what the Run on menu asks before a run.

use crate::devops::{self, Tool};
use crate::devops_server::{self, ServerTools};
use crate::state::AppState;
use tauri::State;

fn tool_of(tool: &str) -> Result<Tool, String> {
    match tool {
        "tofu" => Ok(Tool::Tofu),
        "ansible" => Ok(Tool::Ansible),
        _ => Err(format!("Unknown tool {}", tool)),
    }
}

/// Which of the tool's programs the saved session's server has.
#[tauri::command]
pub async fn devops_server_check(
    app: tauri::AppHandle,
    state: State<'_, AppState>,
    tool: String,
    session_id: String,
) -> Result<ServerTools, String> {
    devops::require(tool_of(&tool)?)?;
    devops_server::check(&app, &state, &session_id, &tool).await
}

/// The folder in the app's own storage for a project's files on this
/// device (phones and tablets, where nothing else can be written).
#[tauri::command]
pub async fn devops_device_folder(tool: String, project_id: String) -> Result<String, String> {
    tool_of(&tool)?;
    Ok(devops_server::device_folder(&tool, &project_id).to_string_lossy().to_string())
}
