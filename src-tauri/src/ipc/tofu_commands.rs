use std::process::Stdio;

fn silent_async_command(program: impl AsRef<std::ffi::OsStr>) -> tokio::process::Command {
    let cmd = tokio::process::Command::new(program);
    // Windows alone needs the flag, so no console window flashes up.
    #[cfg(windows)]
    let cmd = {
        let mut cmd = cmd;
        cmd.creation_flags(0x08000000);
        cmd
    };
    cmd
}

use crate::ssh::client::exec_on_connection;
use crate::devops::{self, Tool};
use crate::state::AppState;
use crate::tofu::runner;
use crate::tofu::binary::{self, BinaryStatus};
use crate::tofu::types::{
    TofuCommand,
    TofuEncryptionConfig,
    BackendCatalogEntry, DataSourceCatalogEntry, DependencyGraph, GeneratedFile,
    HclGenerationResult, ProjectTemplate, ProviderCatalogEntry, ProviderFieldSchema,
    ProviderFieldType, ProviderSchema, ResourceCatalogEntry, TofuBackendConfig,
    TofuCommandRequest, TofuDataSource, TofuEnvironment, TofuExecutionTarget, TofuFmtResult,
    TofuLocal, TofuModuleConfig, TofuOutput, TofuOutputValue, TofuPlanSummary, TofuProject,
    TofuProviderConfig, TofuResourceConfig, TofuVariable, TofuWorkspaceInfo,
};
use tauri::{Emitter, State};
use uuid::Uuid;

async fn projects(state: &AppState) -> Result<crate::devops_projects::ProjectStore<'_>, String> {
    crate::devops_projects::ProjectStore::open(&state.vault_manager, crate::vault::manager::TOFU_PROJECTS_VAULT, "tofu_project").await
}

#[tauri::command]
pub async fn tofu_list_projects(state: State<'_, AppState>) -> Result<Vec<crate::devops_projects::ProjectSummary>, String> {
    devops::require(Tool::Tofu)?;
    let store = projects(&state).await?;
    store.list().await
}

/// Set a project's tags.
#[tauri::command]
pub async fn tofu_set_project_tags(
    state: State<'_, AppState>,
    project_id: String,
    tags: Vec<String>,
) -> Result<TofuProject, String> {
    devops::require(Tool::Tofu)?;
    let store = projects(&state).await?;
    let mut project = store.get::<TofuProject>(&project_id).await?;
    project.tags = crate::ipc::tag_style_commands::clean_tags(tags);
    store.update(&project_id, &project).await?;
    Ok(project)
}

/// Create a new tofu project: scaffold directory + persist to vault.
#[tauri::command]
pub async fn tofu_create_project(
    state: State<'_, AppState>,
    name: String,
    path: String,
    description: String,
) -> Result<TofuProject, String> {
    devops::require(Tool::Tofu)?;
    let store = projects(&state).await?;
    // Scaffold directory
    crate::tofu::project::scaffold_project(&path, &name)?;

    let now = {
        let dur = std::time::SystemTime::now()
            .duration_since(std::time::UNIX_EPOCH)
            .unwrap();
        let secs = dur.as_secs();
        let days = secs / 86400;
        let time_secs = secs % 86400;
        let hours = time_secs / 3600;
        let minutes = (time_secs % 3600) / 60;
        let seconds = time_secs % 60;
        let mut y = 1970i64;
        let mut remaining = days as i64;
        loop {
            let year_days = if y % 4 == 0 && (y % 100 != 0 || y % 400 == 0) { 366 } else { 365 };
            if remaining < year_days { break; }
            remaining -= year_days;
            y += 1;
        }
        let leap = y % 4 == 0 && (y % 100 != 0 || y % 400 == 0);
        let month_days = [31, if leap { 29 } else { 28 }, 31, 30, 31, 30, 31, 31, 30, 31, 30, 31];
        let mut m = 0usize;
        for &md in &month_days {
            if remaining < md { break; }
            remaining -= md;
            m += 1;
        }
        format!("{:04}-{:02}-{:02}T{:02}:{:02}:{:02}Z", y, m + 1, remaining + 1, hours, minutes, seconds)
    };
    let project = TofuProject {
        id: Uuid::new_v4().to_string(),
        name,
        path,
        description,
        created_at: now.clone(),
        last_opened_at: now,
        providers: vec![],
        variables: vec![],
        environments: vec![],
        active_environment: None,
        resources: vec![],
        outputs: vec![],
        backend: None,
        data_sources: vec![],
        locals: vec![],
        modules: vec![],
        encryption: None,
        tags: vec![],
    };

    store.add(&project.id, &project.name, &project).await?;

    Ok(project)
}

/// Delete a tofu project from vault (does not delete files on disk).
#[tauri::command]
pub async fn tofu_delete_project(
    state: State<'_, AppState>,
    project_id: String,
) -> Result<(), String> {
    devops::require(Tool::Tofu)?;
    let store = projects(&state).await?;
    store.remove(&project_id).await
}

/// Open/load a project and update its last_opened_at timestamp.
#[tauri::command]
pub async fn tofu_open_project(
    state: State<'_, AppState>,
    project_id: String,
) -> Result<TofuProject, String> {
    devops::require(Tool::Tofu)?;
    let store = projects(&state).await?;
    let mut project = store.get::<TofuProject>(&project_id).await?;
    project.last_opened_at = chrono::Utc::now().to_rfc3339_opts(chrono::SecondsFormat::Secs, true);
    store.update(&project_id, &project).await?;
    Ok(project)
}

/// Execute a tofu CLI command, stream output via events. Returns the run_id.
#[tauri::command]
pub async fn tofu_run_command(
    state: State<'_, AppState>,
    app_handle: tauri::AppHandle,
    request: TofuCommandRequest,
) -> Result<String, String> {
    devops::require(Tool::Tofu)?;
    let run_id = Uuid::new_v4().to_string();

    // Get project path, and the encryption passphrase for the run's environment
    let (project_path, extra_env) = project_run_ctx(&state, &request.project_id).await?;

    // Apply without Auto-approve applies the saved plan — that is what the
    // plan was for. No saved plan and no approval is a request nothing can
    // honour, so say so before spawning anything.
    let saved_plan = matches!(request.command, TofuCommand::Apply)
        && !request.auto_approve
        && matches!(request.target, TofuExecutionTarget::Local)
        && std::path::Path::new(&project_path).join(runner::PLAN_FILE).is_file();
    if matches!(request.command, TofuCommand::Apply | TofuCommand::Destroy)
        && !request.auto_approve
        && !saved_plan
    {
        let msg = if matches!(request.command, TofuCommand::Apply) {
            "Run Plan first, then Apply applies exactly what it showed — or turn on Auto-approve."
        } else {
            "Destroy needs Auto-approve: there is no plan to review first."
        };
        let _ = app_handle.emit(
            &format!("tofu-output-{}", run_id),
            crate::tofu::types::TofuCommandEvent {
                run_id: run_id.clone(),
                stream: "stderr".to_string(),
                line: msg.to_string(),
                done: true,
                exit_code: Some(1),
            },
        );
        return Ok(run_id);
    }

    let args = runner::build_command_args(&request, saved_plan);
    let rid = run_id.clone();

    match request.target {
        TofuExecutionTarget::Local => {
            let path = project_path.clone();
            let env = extra_env.clone();
            tokio::spawn(async move {
                let _ = runner::run_local(&path, &args, &rid, &app_handle, &env).await;
            });
        }
        TofuExecutionTarget::Ssh { connection_id } => {
            let ssh_mgr = state.ssh_manager.clone();
            let path = project_path.clone();
            let env = extra_env.clone();
            tokio::spawn(async move {
                let mut manager = ssh_mgr.lock().await;
                let _ = runner::run_remote(
                    &connection_id,
                    &path,
                    &args,
                    &rid,
                    &app_handle,
                    &mut manager,
                    &env,
                )
                .await;
            });
        }
    }

    Ok(run_id)
}

/// Read a file from a tofu project directory.
#[tauri::command]
pub async fn tofu_read_file(
    state: State<'_, AppState>,
    project_id: String,
    filename: String,
) -> Result<String, String> {
    devops::require(Tool::Tofu)?;
    let project = projects(&state).await?.get::<TofuProject>(&project_id).await?;

    let file_path = std::path::Path::new(&project.path).join(&filename);
    std::fs::read_to_string(&file_path)
        .map_err(|e| format!("Failed to read {}: {}", filename, e))
}

/// Write a file to a tofu project directory.
#[tauri::command]
pub async fn tofu_write_file(
    state: State<'_, AppState>,
    project_id: String,
    filename: String,
    content: String,
) -> Result<(), String> {
    devops::require(Tool::Tofu)?;
    let project = projects(&state).await?.get::<TofuProject>(&project_id).await?;

    let file_path = std::path::Path::new(&project.path).join(&filename);
    std::fs::write(&file_path, content)
        .map_err(|e| format!("Failed to write {}: {}", filename, e))
}

/// List .tf files in a tofu project directory.
#[tauri::command]
pub async fn tofu_list_files(
    state: State<'_, AppState>,
    project_id: String,
) -> Result<Vec<String>, String> {
    devops::require(Tool::Tofu)?;
    let project = projects(&state).await?.get::<TofuProject>(&project_id).await?;

    let dir = std::path::Path::new(&project.path);
    if !dir.exists() {
        return Ok(Vec::new());
    }

    let mut files = Vec::new();
    let entries = std::fs::read_dir(dir)
        .map_err(|e| format!("Failed to read directory: {}", e))?;

    for entry in entries.flatten() {
        let name = entry.file_name().to_string_lossy().to_string();
        if name.ends_with(".tf") || name.ends_with(".tfvars") || name.ends_with(".tofu") {
            files.push(name);
        }
    }

    files.sort();
    Ok(files)
}

/// Return the static provider catalog.
#[tauri::command]
pub async fn tofu_get_provider_catalog() -> Result<Vec<ProviderCatalogEntry>, String> {
    devops::require(Tool::Tofu)?;
    Ok(crate::tofu::catalog::get_provider_catalog())
}

/// Update providers on a project and persist to vault.
#[tauri::command]
pub async fn tofu_update_providers(
    state: State<'_, AppState>,
    project_id: String,
    providers: Vec<TofuProviderConfig>,
) -> Result<TofuProject, String> {
    devops::require(Tool::Tofu)?;
    let store = projects(&state).await?;

    let mut project = store.get::<TofuProject>(&project_id).await?;

    project.providers = providers;
    store.update(&project_id, &project).await?;
    Ok(project)
}

/// Update variables on a project and persist to vault.
#[tauri::command]
pub async fn tofu_update_variables(
    state: State<'_, AppState>,
    project_id: String,
    variables: Vec<TofuVariable>,
) -> Result<TofuProject, String> {
    devops::require(Tool::Tofu)?;
    let store = projects(&state).await?;

    let mut project = store.get::<TofuProject>(&project_id).await?;

    project.variables = variables;
    store.update(&project_id, &project).await?;
    Ok(project)
}

/// Update environments and active environment on a project and persist to vault.
#[tauri::command]
pub async fn tofu_update_environments(
    state: State<'_, AppState>,
    project_id: String,
    environments: Vec<TofuEnvironment>,
    active_environment: Option<String>,
) -> Result<TofuProject, String> {
    devops::require(Tool::Tofu)?;
    let store = projects(&state).await?;

    let mut project = store.get::<TofuProject>(&project_id).await?;

    project.environments = environments;
    project.active_environment = active_environment;
    store.update(&project_id, &project).await?;
    Ok(project)
}

/// Preview: generate HCL files from visual configuration, return without writing.
#[tauri::command]
pub async fn tofu_generate_hcl(
    state: State<'_, AppState>,
    project_id: String,
) -> Result<HclGenerationResult, String> {
    devops::require(Tool::Tofu)?;
    let store = projects(&state).await?;

    let project = store.get::<TofuProject>(&project_id).await?;

    let catalog = crate::tofu::catalog::get_provider_catalog();
    let resource_catalog = crate::tofu::resource_catalog::get_resource_catalog();
    let data_source_catalog = crate::tofu::data_catalog::get_data_source_catalog();
    let files = crate::tofu::hcl::generate_all(&project, &catalog, &resource_catalog, &data_source_catalog);

    Ok(HclGenerationResult { files })
}

/// Write generated files to the project directory on disk.
#[tauri::command]
pub async fn tofu_write_generated_files(
    state: State<'_, AppState>,
    project_id: String,
    files: Vec<GeneratedFile>,
) -> Result<(), String> {
    devops::require(Tool::Tofu)?;
    let project = projects(&state).await?.get::<TofuProject>(&project_id).await?;

    let dir = std::path::Path::new(&project.path);
    for file in &files {
        let file_path = dir.join(&file.filename);
        std::fs::write(&file_path, &file.content)
            .map_err(|e| format!("Failed to write {}: {}", file.filename, e))?;
    }

    Ok(())
}

/// Return the static resource catalog.
#[tauri::command]
pub async fn tofu_get_resource_catalog() -> Result<Vec<ResourceCatalogEntry>, String> {
    devops::require(Tool::Tofu)?;
    Ok(crate::tofu::resource_catalog::get_resource_catalog())
}

/// Update resources on a project and persist to vault.
#[tauri::command]
pub async fn tofu_update_resources(
    state: State<'_, AppState>,
    project_id: String,
    resources: Vec<TofuResourceConfig>,
) -> Result<TofuProject, String> {
    devops::require(Tool::Tofu)?;
    let store = projects(&state).await?;

    let mut project = store.get::<TofuProject>(&project_id).await?;

    project.resources = resources;
    store.update(&project_id, &project).await?;
    Ok(project)
}

/// List resources tracked in the tofu state file (non-streaming).
#[tauri::command]
pub async fn tofu_state_list_resources(
    state: State<'_, AppState>,
    project_id: String,
    target: TofuExecutionTarget,
) -> Result<Vec<String>, String> {
    devops::require(Tool::Tofu)?;
    // Get project path
    let (project_path, env) = project_run_ctx(&state, &project_id).await?;

    let output = match target {
        TofuExecutionTarget::Local => {
            let binary = local_binary(&project_path)?;

            let result = silent_async_command(binary)
                .args(["state", "list"])
                .envs(env.iter().cloned())
                .current_dir(&project_path)
                .stdout(Stdio::piped())
                .stderr(Stdio::piped())
                .stdin(Stdio::null())
                .output()
                .await
                .map_err(|e| format!("Failed to run tofu state list: {}", e))?;

            String::from_utf8_lossy(&result.stdout).to_string()
        }
        TofuExecutionTarget::Ssh { connection_id } => {
            let ssh_mgr = state.ssh_manager.clone();
            let manager = ssh_mgr.lock().await;
            let handle = manager
                .get_handle(&connection_id)
                .map_err(|e| e.to_string())?;

            let cmd = format!(
                "cd {} && {}tofu state list",
                runner::shell_escape(&project_path),
                remote_env_prefix(&env)
            );
            exec_on_connection(&handle, &cmd)
                .await
                .map_err(|e| e.to_string())?
        }
    };

    let resources: Vec<String> = output
        .lines()
        .map(|l| l.trim().to_string())
        .filter(|l| !l.is_empty())
        .collect();

    Ok(resources)
}

/// Update outputs on a project and persist to vault.
#[tauri::command]
pub async fn tofu_update_outputs(
    state: State<'_, AppState>,
    project_id: String,
    outputs: Vec<TofuOutput>,
) -> Result<TofuProject, String> {
    devops::require(Tool::Tofu)?;
    let store = projects(&state).await?;

    let mut project = store.get::<TofuProject>(&project_id).await?;

    project.outputs = outputs;
    store.update(&project_id, &project).await?;
    Ok(project)
}

/// Get live output values by running `tofu output -json`.
#[tauri::command]
pub async fn tofu_get_output_values(
    state: State<'_, AppState>,
    project_id: String,
    target: TofuExecutionTarget,
) -> Result<Vec<TofuOutputValue>, String> {
    devops::require(Tool::Tofu)?;
    let (project_path, env) = project_run_ctx(&state, &project_id).await?;

    let output = match target {
        TofuExecutionTarget::Local => {
            let binary = local_binary(&project_path)?;

            let result = silent_async_command(binary)
                .args(["output", "-json"])
                .envs(env.iter().cloned())
                .current_dir(&project_path)
                .stdout(Stdio::piped())
                .stderr(Stdio::piped())
                .stdin(Stdio::null())
                .output()
                .await
                .map_err(|e| format!("Failed to run tofu output: {}", e))?;

            String::from_utf8_lossy(&result.stdout).to_string()
        }
        TofuExecutionTarget::Ssh { connection_id } => {
            let ssh_mgr = state.ssh_manager.clone();
            let manager = ssh_mgr.lock().await;
            let handle = manager
                .get_handle(&connection_id)
                .map_err(|e| e.to_string())?;

            let cmd = format!(
                "cd {} && {}tofu output -json",
                runner::shell_escape(&project_path),
                remote_env_prefix(&env)
            );
            exec_on_connection(&handle, &cmd)
                .await
                .map_err(|e| e.to_string())?
        }
    };

    // Parse JSON: { "name": { "value": ..., "type": "...", "sensitive": bool } }
    let parsed: serde_json::Value = serde_json::from_str(&output)
        .map_err(|e| format!("Failed to parse output JSON: {}", e))?;

    let mut values = Vec::new();
    if let serde_json::Value::Object(map) = parsed {
        for (name, entry) in map {
            let value = entry.get("value").cloned().unwrap_or(serde_json::Value::Null);
            let output_type = entry
                .get("type")
                .and_then(|v| v.as_str())
                .unwrap_or("unknown")
                .to_string();
            let sensitive = entry
                .get("sensitive")
                .and_then(|v| v.as_bool())
                .unwrap_or(false);

            values.push(TofuOutputValue {
                name,
                value,
                output_type,
                sensitive,
            });
        }
    }

    Ok(values)
}

/// Build the dependency graph for a project's resources.
#[tauri::command]
pub async fn tofu_get_dependency_graph(
    state: State<'_, AppState>,
    project_id: String,
) -> Result<DependencyGraph, String> {
    devops::require(Tool::Tofu)?;
    let store = projects(&state).await?;

    let project = store.get::<TofuProject>(&project_id).await?;

    Ok(crate::tofu::graph::build_dependency_graph(&project.resources))
}

/// Return the static project template catalog.
#[tauri::command]
pub async fn tofu_get_templates() -> Result<Vec<ProjectTemplate>, String> {
    devops::require(Tool::Tofu)?;
    Ok(crate::tofu::templates::get_project_templates())
}

/// Apply a template to a project, replacing its providers/variables/resources/outputs.
#[tauri::command]
pub async fn tofu_apply_template(
    state: State<'_, AppState>,
    project_id: String,
    template_id: String,
) -> Result<TofuProject, String> {
    devops::require(Tool::Tofu)?;
    let templates = crate::tofu::templates::get_project_templates();
    let template = templates
        .iter()
        .find(|t| t.id == template_id)
        .ok_or_else(|| format!("Template '{}' not found", template_id))?;

    let store = projects(&state).await?;

    let mut project = store.get::<TofuProject>(&project_id).await?;

    // Apply template data with fresh UUIDs for resource IDs
    project.providers = template.providers.clone();
    project.variables = template.variables.clone();
    project.outputs = template.outputs.clone();

    // Regenerate resource IDs so they're unique
    let mut resources = template.resources.clone();
    for res in &mut resources {
        res.id = Uuid::new_v4().to_string();
    }
    project.resources = resources;

    store
        .update(&project_id, &project)
        .await?;
    Ok(project)
}

/// Update backend config on a project and persist to vault.
#[tauri::command]
pub async fn tofu_update_backend(
    state: State<'_, AppState>,
    project_id: String,
    backend: Option<TofuBackendConfig>,
) -> Result<TofuProject, String> {
    devops::require(Tool::Tofu)?;
    let store = projects(&state).await?;

    let mut project = store.get::<TofuProject>(&project_id).await?;

    project.backend = backend;
    store.update(&project_id, &project).await?;
    Ok(project)
}

/// Throw away the saved plan. Apply then has nothing to apply until the
/// next Plan, which is the point: a plan someone chose not to run must not
/// be the one a later click runs.
#[tauri::command]
pub async fn tofu_discard_plan(
    state: State<'_, AppState>,
    project_id: String,
) -> Result<bool, String> {
    devops::require(Tool::Tofu)?;
    let project_path = {
        let store = projects(&state).await?;
        store.get::<TofuProject>(&project_id).await?.path
    };
    let plan = std::path::Path::new(&project_path).join(runner::PLAN_FILE);
    if !plan.is_file() {
        return Ok(false);
    }
    std::fs::remove_file(&plan).map_err(|e| format!("Could not remove the saved plan: {}", e))?;
    Ok(true)
}

/// Update state encryption on a project and persist to vault.
#[tauri::command]
pub async fn tofu_update_encryption(
    state: State<'_, AppState>,
    project_id: String,
    encryption: Option<TofuEncryptionConfig>,
) -> Result<TofuProject, String> {
    devops::require(Tool::Tofu)?;
    let store = projects(&state).await?;

    let mut project = store.get::<TofuProject>(&project_id).await?;

    project.encryption = encryption;
    store.update(&project_id, &project).await?;
    Ok(project)
}

/// Update data sources on a project and persist to vault.
#[tauri::command]
pub async fn tofu_update_data_sources(
    state: State<'_, AppState>,
    project_id: String,
    data_sources: Vec<TofuDataSource>,
) -> Result<TofuProject, String> {
    devops::require(Tool::Tofu)?;
    let store = projects(&state).await?;

    let mut project = store.get::<TofuProject>(&project_id).await?;

    project.data_sources = data_sources;
    store.update(&project_id, &project).await?;
    Ok(project)
}

/// Return the static data source catalog.
#[tauri::command]
pub async fn tofu_get_data_source_catalog() -> Result<Vec<DataSourceCatalogEntry>, String> {
    devops::require(Tool::Tofu)?;
    Ok(crate::tofu::data_catalog::get_data_source_catalog())
}

/// Update locals on a project and persist to vault.
#[tauri::command]
pub async fn tofu_update_locals(
    state: State<'_, AppState>,
    project_id: String,
    locals: Vec<TofuLocal>,
) -> Result<TofuProject, String> {
    devops::require(Tool::Tofu)?;
    let store = projects(&state).await?;

    let mut project = store.get::<TofuProject>(&project_id).await?;

    project.locals = locals;
    store.update(&project_id, &project).await?;
    Ok(project)
}

/// Update modules on a project and persist to vault.
#[tauri::command]
pub async fn tofu_update_modules(
    state: State<'_, AppState>,
    project_id: String,
    modules: Vec<TofuModuleConfig>,
) -> Result<TofuProject, String> {
    devops::require(Tool::Tofu)?;
    let store = projects(&state).await?;

    let mut project = store.get::<TofuProject>(&project_id).await?;

    project.modules = modules;
    store.update(&project_id, &project).await?;
    Ok(project)
}

/// Return the static backend catalog.
#[tauri::command]
pub async fn tofu_get_backend_catalog() -> Result<Vec<BackendCatalogEntry>, String> {
    devops::require(Tool::Tofu)?;
    Ok(crate::tofu::backend_catalog::get_backend_catalog())
}

/// List workspaces and current workspace.
#[tauri::command]
pub async fn tofu_workspace_list(
    state: State<'_, AppState>,
    project_id: String,
    target: TofuExecutionTarget,
) -> Result<TofuWorkspaceInfo, String> {
    devops::require(Tool::Tofu)?;
    let (project_path, env) = project_run_ctx(&state, &project_id).await?;

    let output = run_tofu_sync(&state, &target, &project_path, &env, &["workspace", "list"]).await?;

    let mut workspaces = Vec::new();
    let mut current = String::from("default");

    for line in output.lines() {
        let trimmed = line.trim();
        if trimmed.is_empty() {
            continue;
        }
        if let Some(name) = trimmed.strip_prefix("* ") {
            current = name.trim().to_string();
            workspaces.push(name.trim().to_string());
        } else {
            workspaces.push(trimmed.to_string());
        }
    }

    if workspaces.is_empty() {
        workspaces.push("default".to_string());
    }

    Ok(TofuWorkspaceInfo {
        workspaces,
        current,
    })
}

/// Create a new workspace.
#[tauri::command]
pub async fn tofu_workspace_new(
    state: State<'_, AppState>,
    project_id: String,
    target: TofuExecutionTarget,
    name: String,
) -> Result<(), String> {
    devops::require(Tool::Tofu)?;
    let (project_path, env) = project_run_ctx(&state, &project_id).await?;

    run_tofu_sync(&state, &target, &project_path, &env, &["workspace", "new", &name]).await?;
    Ok(())
}

/// Select (switch to) a workspace.
#[tauri::command]
pub async fn tofu_workspace_select(
    state: State<'_, AppState>,
    project_id: String,
    target: TofuExecutionTarget,
    name: String,
) -> Result<(), String> {
    devops::require(Tool::Tofu)?;
    let (project_path, env) = project_run_ctx(&state, &project_id).await?;

    run_tofu_sync(&state, &target, &project_path, &env, &["workspace", "select", &name]).await?;
    Ok(())
}

/// Delete a workspace.
#[tauri::command]
pub async fn tofu_workspace_delete(
    state: State<'_, AppState>,
    project_id: String,
    target: TofuExecutionTarget,
    name: String,
) -> Result<(), String> {
    devops::require(Tool::Tofu)?;
    let (project_path, env) = project_run_ctx(&state, &project_id).await?;

    run_tofu_sync(&state, &target, &project_path, &env,
        &["workspace", "delete", "-force", &name],
    )
    .await?;
    Ok(())
}

/// Format HCL files.
#[tauri::command]
pub async fn tofu_fmt(
    state: State<'_, AppState>,
    project_id: String,
    target: TofuExecutionTarget,
    check_only: bool,
) -> Result<TofuFmtResult, String> {
    devops::require(Tool::Tofu)?;
    let (project_path, env) = project_run_ctx(&state, &project_id).await?;

    let args = if check_only {
        vec!["fmt", "-check", "-list=true"]
    } else {
        vec!["fmt", "-list=true"]
    };

    let output = run_tofu_sync_full(&state, &target, &project_path, &env, &args).await;

    match output {
        Ok(stdout) => {
            let changed_files: Vec<String> = stdout
                .lines()
                .map(|l| l.trim().to_string())
                .filter(|l| !l.is_empty())
                .collect();
            Ok(TofuFmtResult {
                success: true,
                changed_files,
                error: None,
            })
        }
        Err(e) => Ok(TofuFmtResult {
            success: false,
            changed_files: vec![],
            error: Some(e),
        }),
    }
}

/// Show plan JSON and parse into structured summary.
#[tauri::command]
pub async fn tofu_show_plan_json(
    state: State<'_, AppState>,
    project_id: String,
    target: TofuExecutionTarget,
) -> Result<TofuPlanSummary, String> {
    devops::require(Tool::Tofu)?;
    let (project_path, env) = project_run_ctx(&state, &project_id).await?;

    let output =
        run_tofu_sync(&state, &target, &project_path, &env, &["show", "-json", ".reach-plan"]).await?;

    crate::tofu::plan_parser::parse_plan_json(&output)
}

/// Fetch provider schemas by running `tofu providers schema -json`, cache results.
#[tauri::command]
pub async fn tofu_fetch_schema(
    state: State<'_, AppState>,
    project_id: String,
    target: TofuExecutionTarget,
) -> Result<Vec<ProviderSchema>, String> {
    devops::require(Tool::Tofu)?;
    let cache_key = projects(&state).await?.schema_key(&project_id);
    let (project_path, env) = project_run_ctx(&state, &project_id).await?;

    let output =
        run_tofu_sync(&state, &target, &project_path, &env, &["providers", "schema", "-json"]).await?;

    let schemas = crate::tofu::schema::parse_schema_json(&output)?;

    // Cache the result
    let mut cache = state.tofu_schema_cache.lock().await;
    cache.cache.insert(cache_key, schemas.clone());

    Ok(schemas)
}

/// Return cached provider schemas for a project (no CLI call).
#[tauri::command]
pub async fn tofu_get_cached_schema(
    state: State<'_, AppState>,
    project_id: String,
) -> Result<Option<Vec<ProviderSchema>>, String> {
    devops::require(Tool::Tofu)?;
    let store = projects(&state).await?;
    store.get::<crate::devops_projects::ProjectSummary>(&project_id).await?;
    let key = store.schema_key(&project_id);
    let cache = state.tofu_schema_cache.lock().await;
    Ok(cache.cache.get(&key).cloned())
}

/// Get resource fields from dynamic schema, falling back to static catalog.
#[tauri::command]
pub async fn tofu_get_schema_resource_fields(
    state: State<'_, AppState>,
    project_id: String,
    resource_type: String,
) -> Result<Vec<ProviderFieldSchema>, String> {
    devops::require(Tool::Tofu)?;
    // Try dynamic schema first
    let store = projects(&state).await?;
    store.get::<crate::devops_projects::ProjectSummary>(&project_id).await?;
    let key = store.schema_key(&project_id);
    let cache = state.tofu_schema_cache.lock().await;
    if let Some(schemas) = cache.cache.get(&key) {
        for provider in schemas {
            for rs in &provider.resource_schemas {
                if rs.resource_type == resource_type {
                    // Convert SchemaAttribute → ProviderFieldSchema
                    let fields: Vec<ProviderFieldSchema> = rs
                        .attributes
                        .iter()
                        .map(|attr| {
                            let field_type = if attr.sensitive {
                                ProviderFieldType::Sensitive
                            } else {
                                match attr.attr_type.as_str() {
                                    "number" => ProviderFieldType::Number,
                                    "bool" => ProviderFieldType::Bool,
                                    _ => ProviderFieldType::String,
                                }
                            };
                            ProviderFieldSchema {
                                name: attr.name.clone(),
                                label: attr.name.replace('_', " "),
                                field_type,
                                required: attr.required,
                                default_value: None,
                                options: vec![],
                                help_text: if attr.description.is_empty() {
                                    None
                                } else {
                                    Some(attr.description.clone())
                                },
                            }
                        })
                        .collect();
                    return Ok(fields);
                }
            }
        }
    }
    drop(cache);

    // Fall back to static catalog
    let static_catalog = crate::tofu::resource_catalog::get_resource_catalog();
    if let Some(entry) = static_catalog.iter().find(|e| e.resource_type == resource_type) {
        return Ok(entry.fields.clone());
    }

    Ok(vec![])
}

/// A project's folder and the variables every run of it needs: today the
/// state/plan encryption passphrase, without which an encrypted state can't
/// be listed, read or planned against.
async fn project_run_ctx(
    state: &State<'_, AppState>,
    project_id: &str,
) -> Result<(String, Vec<(String, String)>), String> {
    let store = projects(state).await?;
    let p = store.get::<TofuProject>(project_id).await?;
    let mut env: Vec<(String, String)> = Vec::new();
    if let Some(enc) = p.encryption.as_ref().filter(|e| e.active()) {
        env.push((
            format!("TF_VAR_{}", crate::tofu::types::TofuEncryptionConfig::VAR),
            enc.passphrase.clone(),
        ));
    }
    Ok((p.path, env))
}

/// The binary a local run of this project uses — the same choice Plan and
/// Apply make (pinned or newest managed OpenTofu, then PATH), so State,
/// Outputs, Workspaces and Format never talk to a different tool.
fn local_binary(project_dir: &str) -> Result<std::path::PathBuf, String> {
    match binary::resolve(Some(std::path::Path::new(project_dir))) {
        Ok(b) => Ok(b.path),
        Err(binary::ResolveError::PinnedNotInstalled(v)) => Err(format!(
            "This project pins OpenTofu {}, which is not installed yet. Run Plan or install it in the toolchain panel.",
            v
        )),
        Err(binary::ResolveError::NotFound) => Err("OpenTofu CLI not found".to_string()),
    }
}

/// `KEY='value' ` pairs for a remote shell, which has no other way to take
/// them (see `runner::run_remote`).
fn remote_env_prefix(env: &[(String, String)]) -> String {
    env.iter()
        .map(|(k, v)| format!("{}={} ", k, runner::shell_quote(v)))
        .collect()
}

/// Helper: run a tofu command synchronously and return stdout.
async fn run_tofu_sync(
    state: &State<'_, AppState>,
    target: &TofuExecutionTarget,
    working_dir: &str,
    env: &[(String, String)],
    args: &[&str],
) -> Result<String, String> {
    match target {
        TofuExecutionTarget::Local => {
            let binary = local_binary(working_dir)?;

            let result = silent_async_command(binary)
                .args(args)
                .envs(env.iter().cloned())
                .current_dir(working_dir)
                .stdout(Stdio::piped())
                .stderr(Stdio::piped())
                .stdin(Stdio::null())
                .output()
                .await
                .map_err(|e| format!("Failed to run tofu: {}", e))?;

            if !result.status.success() {
                let stderr = String::from_utf8_lossy(&result.stderr).to_string();
                return Err(format!(
                    "Command failed (exit {}): {}",
                    result.status.code().unwrap_or(-1),
                    stderr
                ));
            }

            Ok(String::from_utf8_lossy(&result.stdout).to_string())
        }
        TofuExecutionTarget::Ssh { connection_id } => {
            let ssh_mgr = state.ssh_manager.clone();
            let manager = ssh_mgr.lock().await;
            let handle = manager
                .get_handle(connection_id)
                .map_err(|e| e.to_string())?;

            let cmd = format!(
                "cd {} && {}tofu {}",
                runner::shell_escape(working_dir),
                remote_env_prefix(env),
                args.join(" ")
            );
            exec_on_connection(&handle, &cmd)
                .await
                .map_err(|e| e.to_string())
        }
    }
}

/// Helper: run a tofu command synchronously, return stdout on success, error with stderr on failure.
async fn run_tofu_sync_full(
    state: &State<'_, AppState>,
    target: &TofuExecutionTarget,
    working_dir: &str,
    env: &[(String, String)],
    args: &[&str],
) -> Result<String, String> {
    match target {
        TofuExecutionTarget::Local => {
            let binary = local_binary(working_dir)?;

            let result = silent_async_command(binary)
                .args(args)
                .envs(env.iter().cloned())
                .current_dir(working_dir)
                .stdout(Stdio::piped())
                .stderr(Stdio::piped())
                .stdin(Stdio::null())
                .output()
                .await
                .map_err(|e| format!("Failed to run tofu: {}", e))?;

            let stdout = String::from_utf8_lossy(&result.stdout).to_string();
            let stderr = String::from_utf8_lossy(&result.stderr).to_string();

            // fmt returns exit code 3 when files need formatting (check mode)
            if result.status.success() || result.status.code() == Some(3) {
                Ok(stdout)
            } else {
                Err(format!("{}{}", stderr, stdout))
            }
        }
        TofuExecutionTarget::Ssh { connection_id } => {
            let ssh_mgr = state.ssh_manager.clone();
            let manager = ssh_mgr.lock().await;
            let handle = manager
                .get_handle(connection_id)
                .map_err(|e| e.to_string())?;

            let cmd = format!(
                "cd {} && {}tofu {}",
                runner::shell_escape(working_dir),
                remote_env_prefix(env),
                args.join(" ")
            );
            exec_on_connection(&handle, &cmd)
                .await
                .map_err(|e| e.to_string())
        }
    }
}

/// Which OpenTofu a project runs, what is installed, and what it pins.
#[tauri::command]
pub async fn tofu_binary_status(
    state: State<'_, AppState>,
    project_id: Option<String>,
) -> Result<BinaryStatus, String> {
    devops::require(Tool::Tofu)?;
    let dir = match project_id {
        Some(id) => {
            let store = projects(&state).await?;
            Some(std::path::PathBuf::from(store.get::<TofuProject>(&id).await?.path))
        }
        None => None,
    };
    Ok(binary::status(dir.as_deref()))
}

/// Download and verify a version (latest when none is given). Progress goes
/// out on `toolchain-install-tofu`, the same channel the setup screen reads.
#[tauri::command]
pub async fn tofu_binary_install(
    app_handle: tauri::AppHandle,
    version: Option<String>,
) -> Result<String, String> {
    devops::require(Tool::Tofu)?;
    let h = app_handle.clone();
    let report = move |m: &str| crate::toolchain::install::emit_progress(&h, "tofu", m);
    match binary::install(version, report).await {
        Ok(v) => {
            crate::toolchain::install::emit_done(&app_handle, "tofu", true, &v);
            Ok(v)
        }
        Err(e) => {
            crate::toolchain::install::emit_done(&app_handle, "tofu", false, &e);
            Err(e)
        }
    }
}

/// Write (or clear) the project's `.opentofu-version`.
#[tauri::command]
pub async fn tofu_binary_pin(
    state: State<'_, AppState>,
    project_id: String,
    version: Option<String>,
) -> Result<BinaryStatus, String> {
    devops::require(Tool::Tofu)?;
    let dir = {
        let store = projects(&state).await?;
        std::path::PathBuf::from(store.get::<TofuProject>(&project_id).await?.path)
    };
    binary::write_pin(&dir, version.as_deref())?;
    Ok(binary::status(Some(&dir)))
}

#[tauri::command]
pub async fn tofu_binary_remove(version: String) -> Result<(), String> {
    devops::require(Tool::Tofu)?;
    binary::remove(&version)
}
