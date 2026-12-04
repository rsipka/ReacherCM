use tauri::State;

use crate::ansible::{engine, runner};
use tauri::Emitter;
use crate::ansible::types::{
    AnsibleCollection, AnsibleCommandRequest, AnsibleExecutionTarget, AnsibleInventoryGroup,
    AnsibleInventoryHost, AnsibleProject, AnsibleRole,
};
use crate::devops::{self, Tool};
use crate::state::AppState;

/// The project's folder on this computer: where it was made, or where it
/// was downloaded to from the vault.
pub(crate) async fn here(project: &AnsibleProject) -> std::path::PathBuf {
    crate::ansible::sync::project_dir(&project.id, &project.path).await
}

pub(crate) async fn projects(state: &AppState) -> Result<crate::devops_projects::ProjectStore<'_>, String> {
    crate::devops_projects::ProjectStore::open(&state.vault_manager, crate::vault::manager::ANSIBLE_PROJECTS_VAULT, "ansible_project").await
}

#[tauri::command]
pub async fn ansible_list_projects(
    state: State<'_, AppState>,
) -> Result<Vec<crate::devops_projects::ProjectSummary>, String> {
    devops::require(Tool::Ansible)?;
    let store = projects(&state).await?;
    store.list().await
}

#[tauri::command]
pub async fn ansible_create_project(
    state: State<'_, AppState>,
    name: String,
    path: String,
    description: String,
) -> Result<AnsibleProject, String> {
    devops::require(Tool::Ansible)?;
    let store = projects(&state).await?;
    let id = uuid::Uuid::new_v4().to_string();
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

    crate::ansible::project::scaffold_project(&path, &name)?;

    let project = AnsibleProject {
        id,
        name,
        path,
        description,
        created_at: now.clone(),
        last_opened_at: now,
        inventory_hosts: vec![],
        inventory_groups: vec![],
        vault_password: None,
    };

    store.add(&project.id, &project.name, &project).await?;
    Ok(project)
}

#[tauri::command]
pub async fn ansible_delete_project(
    state: State<'_, AppState>,
    project_id: String,
) -> Result<(), String> {
    devops::require(Tool::Ansible)?;
    let store = projects(&state).await?;
    store.remove(&project_id).await?;
    drop(store);
    // Its files in the vault go with it; the folder on disk stays.
    crate::ipc::ansible_sync_commands::delete_file_records(&state, &project_id).await?;
    crate::ansible::sync::forget_local_project(&project_id).await;
    Ok(())
}

#[tauri::command]
pub async fn ansible_open_project(
    state: State<'_, AppState>,
    project_id: String,
) -> Result<AnsibleProject, String> {
    devops::require(Tool::Ansible)?;
    let store = projects(&state).await?;
    let mut project = store.get::<AnsibleProject>(&project_id).await?;
    project.last_opened_at = chrono::Utc::now().to_rfc3339_opts(chrono::SecondsFormat::Secs, true);
    store.update(&project_id, &project).await?;
    drop(store);
    // The folder on this computer, which may not be the one it was made in.
    project.path = here(&project).await.to_string_lossy().to_string();
    Ok(project)
}

#[tauri::command]
pub async fn ansible_update_inventory(
    state: State<'_, AppState>,
    project_id: String,
    hosts: Vec<AnsibleInventoryHost>,
    groups: Vec<AnsibleInventoryGroup>,
) -> Result<AnsibleProject, String> {
    devops::require(Tool::Ansible)?;
    let store = projects(&state).await?;
    let mut project = store.get::<AnsibleProject>(&project_id).await?;
    project.inventory_hosts = hosts;
    project.inventory_groups = groups;
    store.update(&project_id, &project).await?;
    Ok(project)
}

#[tauri::command]
pub async fn ansible_list_files(
    state: State<'_, AppState>,
    project_id: String,
) -> Result<Vec<String>, String> {
    devops::require(Tool::Ansible)?;
    let project = projects(&state).await?.get::<AnsibleProject>(&project_id).await?;
    let dir = here(&project).await;
    tokio::task::spawn_blocking(move || Ok(list_project_files(&dir)))
        .await
        .map_err(|e| e.to_string())?
}

/// Text files a project is made of, as slash-separated paths relative to
/// its folder: playbooks, inventories, group_vars, roles. Installed
/// collections, virtualenvs and VCS folders are left out.
pub(crate) fn list_project_files(dir: &std::path::Path) -> Vec<String> {
    const MAX_FILES: usize = 5000;
    const MAX_DEPTH: usize = 8;
    const EXTS: &[&str] = &[
        "yml", "yaml", "ini", "cfg", "j2", "json", "txt", "md", "toml", "conf", "sh", "py", "ps1",
    ];
    let mut files = Vec::new();
    let mut stack = vec![(dir.to_path_buf(), 0usize)];
    while let Some((d, depth)) = stack.pop() {
        let Ok(entries) = std::fs::read_dir(&d) else { continue };
        for entry in entries.flatten() {
            let Ok(ft) = entry.file_type() else { continue };
            let name = entry.file_name().to_string_lossy().to_string();
            let path = entry.path();
            if ft.is_dir() {
                if depth < MAX_DEPTH && !name.starts_with('.') && !engine::SKIP_DIRS.contains(&name.as_str()) && name != "ansible_collections" {
                    stack.push((path, depth + 1));
                }
                continue;
            }
            if !ft.is_file() {
                continue;
            }
            let Ok(rel) = path.strip_prefix(dir) else { continue };
            let rel = rel.to_string_lossy().replace('\\', "/");
            let ext = std::path::Path::new(&name).extension().and_then(|e| e.to_str()).unwrap_or("");
            // group_vars/host_vars files and plain `hosts` often have no extension.
            let in_vars = rel.starts_with("group_vars/") || rel.starts_with("host_vars/") || rel.contains("/group_vars/") || rel.contains("/host_vars/");
            let known = EXTS.contains(&ext.to_ascii_lowercase().as_str()) || name == "hosts" || (ext.is_empty() && in_vars);
            if known && !name.starts_with('.') {
                files.push(rel);
                if files.len() >= MAX_FILES {
                    files.sort();
                    return files;
                }
            }
        }
    }
    files.sort();
    files
}

/// A path inside the project folder, from a relative path the UI sent.
/// Absolute paths and `..` are refused, so nothing outside the folder is
/// read or written.
pub(crate) fn project_file(base: &str, rel: &str) -> Result<std::path::PathBuf, String> {
    use std::path::Component;
    let p = std::path::Path::new(rel);
    if rel.trim().is_empty() || p.components().any(|c| !matches!(c, Component::Normal(_))) {
        return Err(format!("Not a file inside the project: {}", rel));
    }
    Ok(std::path::Path::new(base).join(p))
}

#[tauri::command]
pub async fn ansible_read_file(
    state: State<'_, AppState>,
    project_id: String,
    filename: String,
) -> Result<String, String> {
    devops::require(Tool::Ansible)?;
    let project = projects(&state).await?.get::<AnsibleProject>(&project_id).await?;

    let file_path = project_file(&here(&project).await.to_string_lossy(), &filename)?;
    std::fs::read_to_string(&file_path)
        .map_err(|e| format!("Failed to read file: {}", e))
}

#[tauri::command]
pub async fn ansible_write_file(
    state: State<'_, AppState>,
    project_id: String,
    filename: String,
    content: String,
) -> Result<(), String> {
    devops::require(Tool::Ansible)?;
    let project = projects(&state).await?.get::<AnsibleProject>(&project_id).await?;

    let file_path = project_file(&here(&project).await.to_string_lossy(), &filename)?;
    if let Some(parent) = file_path.parent() {
        std::fs::create_dir_all(parent).map_err(|e| format!("Failed to create folder: {}", e))?;
    }
    std::fs::write(&file_path, content)
        .map_err(|e| format!("Failed to write file: {}", e))
}

#[tauri::command]
pub async fn ansible_run_command(
    state: State<'_, AppState>,
    app_handle: tauri::AppHandle,
    request: AnsibleCommandRequest,
) -> Result<String, String> {
    devops::require(Tool::Ansible)?;
    let run_id = uuid::Uuid::new_v4().to_string();

    let project = projects(&state).await?.get::<AnsibleProject>(&request.project_id).await?;

    let working_dir = here(&project).await.to_string_lossy().to_string();
    let vault_password = project.vault_password;
    let project_id = project.id;
    let target = request.target.clone();
    let rid = run_id.clone();
    let ssh_mgr = state.ssh_manager.clone();

    let system = |handle: &tauri::AppHandle, rid: &str, line: String| {
        let _ = handle.emit(
            &format!("ansible-output-{}", rid),
            crate::ansible::types::AnsibleCommandEvent {
                run_id: rid.to_string(),
                stream: "system".to_string(),
                line,
                done: false,
                exit_code: None,
            },
        );
    };

    tokio::spawn(async move {
        match target {
            AnsibleExecutionTarget::Local | AnsibleExecutionTarget::Wsl => {
                // The password as a file only this user can read, gone when
                // the run is. WSL reads Windows files through /mnt, so the
                // same file serves both engines.
                let pass_file = match vault_password.as_deref().map(engine::write_local_secret) {
                    Some(Ok(p)) => Some(p),
                    Some(Err(e)) => {
                        system(&app_handle, &rid, format!("Could not stage the vault password: {}", e));
                        None
                    }
                    None => None,
                };
                let pass_arg = pass_file.as_ref().map(|p| match target {
                    AnsibleExecutionTarget::Wsl => crate::toolchain::detect::windows_to_wsl_path(&p.to_string_lossy()),
                    _ => p.to_string_lossy().to_string(),
                });
                let (binary, args) = runner::build_command_args(&request, pass_arg.as_deref());
                let _ = match target {
                    AnsibleExecutionTarget::Wsl => runner::run_wsl(&working_dir, &binary, &args, &rid, &app_handle).await,
                    _ => runner::run_local(&working_dir, &binary, &args, &rid, &app_handle).await,
                };
                if let Some(p) = pass_file {
                    let _ = std::fs::remove_file(p);
                }
            }
            AnsibleExecutionTarget::Container => {
                let Some(runtime) = engine::container_runtime() else {
                    runner::fail_run(&rid, &app_handle, "No container runtime found (podman or docker).");
                    return;
                };
                let pass_file = match vault_password.as_deref().map(engine::write_local_secret) {
                    Some(Ok(p)) => Some(p),
                    Some(Err(e)) => {
                        system(&app_handle, &rid, format!("Could not stage the vault password: {}", e));
                        None
                    }
                    None => None,
                };
                // Inside the container the file sits where the mount puts it.
                let pass_arg = pass_file.as_ref().map(|_| "/runner/.vault-pass".to_string());
                let (binary, args) = runner::build_command_args(&request, pass_arg.as_deref());
                system(&app_handle, &rid, format!("Running in {} · {}", runtime, engine::EE_IMAGE));
                let _ = runner::run_container(&runtime, &working_dir, &binary, &args, &rid, &app_handle, pass_file.as_deref()).await;
                if let Some(p) = pass_file {
                    let _ = std::fs::remove_file(p);
                }
            }
            AnsibleExecutionTarget::Ssh { connection_id } => {
                let handle = {
                    let ssh = ssh_mgr.lock().await;
                    match ssh.get_handle(&connection_id) {
                        Ok(h) => h,
                        Err(e) => {
                            runner::fail_run(&rid, &app_handle, &format!("Connection is not open: {}", e));
                            return;
                        }
                    }
                };
                // The project goes first, every time: what runs is what is
                // on disk here, not whatever was synced last week.
                system(&app_handle, &rid, "Syncing project to the remote host…".to_string());
                let remote_dir = match engine::sync_project(&handle, std::path::Path::new(&working_dir), &project_id).await {
                    Ok((dir, files, bytes)) => {
                        system(&app_handle, &rid, format!("Synced {} files ({} KB) to {}", files, bytes.div_ceil(1024), dir));
                        dir
                    }
                    Err(e) => {
                        runner::fail_run(&rid, &app_handle, &e);
                        return;
                    }
                };
                let pass_path = format!("{}/.vault-pass", remote_dir);
                let mut pass_arg = None;
                if let Some(pw) = vault_password.as_deref() {
                    match engine::write_remote_secret(&handle, &pass_path, pw).await {
                        Ok(()) => pass_arg = Some(pass_path.clone()),
                        Err(e) => system(&app_handle, &rid, format!("Could not stage the vault password: {}", e)),
                    }
                }
                let (binary, args) = runner::build_command_args(&request, pass_arg.as_deref());
                let mut ssh = ssh_mgr.lock().await;
                let _ = runner::run_remote(&connection_id, &remote_dir, &binary, &args, &rid, &app_handle, &mut ssh).await;
                drop(ssh);
                if pass_arg.is_some() {
                    engine::remove_remote_file(&handle, &pass_path).await;
                }
            }
        }
    });

    Ok(run_id)
}

/// The engines this machine can offer on its own.
#[tauri::command]
pub async fn ansible_engines() -> Result<Vec<engine::EngineInfo>, String> {
    devops::require(Tool::Ansible)?;
    tokio::task::spawn_blocking(engine::detect_local_engines)
        .await
        .map_err(|e| e.to_string())
}

/// Whether an open connection can act as a control node.
#[tauri::command]
pub async fn ansible_remote_engine(
    state: State<'_, AppState>,
    connection_id: String,
) -> Result<engine::EngineInfo, String> {
    devops::require(Tool::Ansible)?;
    let (handle, label) = {
        let ssh = state.ssh_manager.lock().await;
        let h = ssh.get_handle(&connection_id).map_err(|e| e.to_string())?;
        let label = ssh
            .list_connections()
            .into_iter()
            .find(|c| c.id == connection_id)
            .map(|c| format!("{}@{}", c.username, c.host))
            .unwrap_or_else(|| connection_id.clone());
        (h, label)
    };
    Ok(engine::remote(&handle, &label).await)
}

#[tauri::command]
pub async fn ansible_list_roles(
    state: State<'_, AppState>,
    project_id: String,
) -> Result<Vec<AnsibleRole>, String> {
    devops::require(Tool::Ansible)?;
    let project = projects(&state).await?.get::<AnsibleProject>(&project_id).await?;

    // Try to list roles from the project's roles directory
    let roles_dir = here(&project).await.join("roles");
    let mut roles = Vec::new();
    if roles_dir.exists() {
        if let Ok(entries) = std::fs::read_dir(&roles_dir) {
            for entry in entries.flatten() {
                if let Ok(ft) = entry.file_type() {
                    if ft.is_dir() {
                        if let Some(name) = entry.file_name().to_str() {
                            roles.push(AnsibleRole {
                                name: name.to_string(),
                                version: None,
                            });
                        }
                    }
                }
            }
        }
    }
    roles.sort_by(|a, b| a.name.cmp(&b.name));
    Ok(roles)
}

#[tauri::command]
pub async fn ansible_list_collections(
    state: State<'_, AppState>,
    project_id: String,
) -> Result<Vec<AnsibleCollection>, String> {
    devops::require(Tool::Ansible)?;
    let project = projects(&state).await?.get::<AnsibleProject>(&project_id).await?;

    // Try to list collections from the project's collections directory
    let collections_dir = here(&project).await.join("collections");
    let mut collections = Vec::new();
    if collections_dir.exists() {
        let ansible_collections = collections_dir.join("ansible_collections");
        if ansible_collections.exists() {
            if let Ok(namespaces) = std::fs::read_dir(&ansible_collections) {
                for ns in namespaces.flatten() {
                    if let Ok(ft) = ns.file_type() {
                        if ft.is_dir() {
                            if let Ok(colls) = std::fs::read_dir(ns.path()) {
                                for coll in colls.flatten() {
                                    if let Ok(ct) = coll.file_type() {
                                        if ct.is_dir() {
                                            let name = format!(
                                                "{}.{}",
                                                ns.file_name().to_string_lossy(),
                                                coll.file_name().to_string_lossy()
                                            );
                                            collections.push(AnsibleCollection {
                                                name,
                                                version: None,
                                            });
                                        }
                                    }
                                }
                            }
                        }
                    }
                }
            }
        }
    }
    collections.sort_by(|a, b| a.name.cmp(&b.name));
    Ok(collections)
}

#[tauri::command]
pub async fn ansible_vault_view(
    state: State<'_, AppState>,
    project_id: String,
    vault_file: String,
) -> Result<String, String> {
    devops::require(Tool::Ansible)?;
    let project = projects(&state).await?.get::<AnsibleProject>(&project_id).await?;

    let file_path = project_file(&here(&project).await.to_string_lossy(), &vault_file)?;
    if !file_path.exists() {
        return Err("File not found".to_string());
    }

    // Read raw file content (viewing encrypted content)
    std::fs::read_to_string(&file_path)
        .map_err(|e| format!("Failed to read vault file: {}", e))
}

#[cfg(test)]
mod tests {
    use super::{list_project_files, project_file};

    #[test]
    fn project_files_stay_inside_the_project() {
        assert!(project_file("/p", "inventory.ini").is_ok());
        assert!(project_file("/p", "inventories/prod/hosts.yml").is_ok());
        assert!(project_file("/p", "../etc/passwd").is_err());
        assert!(project_file("/p", "a/../../b").is_err());
        assert!(project_file("/p", "/etc/passwd").is_err());
        assert!(project_file("/p", "").is_err());
    }

    #[test]
    fn lists_nested_project_files_and_skips_the_rest() {
        let dir = std::env::temp_dir().join(format!("reach-ansible-list-{}", uuid::Uuid::new_v4()));
        for (path, body) in [
            ("site.yml", "---\n"),
            ("hosts", "a\n"),
            ("inventories/prod/hosts.yml", "all: {}\n"),
            ("group_vars/web", "x: 1\n"),
            ("roles/r/tasks/main.yml", "---\n"),
            (".git/config", ""),
            ("collections/ansible_collections/ns/c/galaxy.yml", ""),
            ("image.png", ""),
        ] {
            let p = dir.join(path);
            std::fs::create_dir_all(p.parent().unwrap()).unwrap();
            std::fs::write(p, body).unwrap();
        }
        let files = list_project_files(&dir);
        std::fs::remove_dir_all(&dir).ok();
        assert_eq!(
            files,
            vec!["group_vars/web", "hosts", "inventories/prod/hosts.yml", "roles/r/tasks/main.yml", "site.yml"]
        );
    }
}
