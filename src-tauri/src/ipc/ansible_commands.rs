use tauri::State;

use crate::ansible::{engine, logins, runner};
use tauri::Emitter;
use crate::ansible::types::{
    AnsibleCollection, AnsibleCommand, AnsibleCommandRequest, AnsibleExecutionTarget, AnsibleInventoryGroup,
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
    // A typed `~/…` means the home folder; a relative path would land
    // wherever the app happened to start, so it is refused.
    let path = crate::ssh::client::expand_tilde(path.trim()).to_string_lossy().to_string();
    if !std::path::Path::new(&path).is_absolute() {
        return Err("Choose the project's folder, or type its full path.".into());
    }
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
        tags: vec![],
        logins: vec![],
        vault_password_credential: None,
        run_server: None,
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

/// Set a project's tags.
#[tauri::command]
pub async fn ansible_set_project_tags(
    state: State<'_, AppState>,
    project_id: String,
    tags: Vec<String>,
) -> Result<AnsibleProject, String> {
    devops::require(Tool::Ansible)?;
    let store = projects(&state).await?;
    let mut project = store.get::<AnsibleProject>(&project_id).await?;
    project.tags = crate::ipc::tag_style_commands::clean_tags(tags);
    store.update(&project_id, &project).await?;
    Ok(project)
}

/// Choose the server the project runs on (`None`: none).
#[tauri::command]
pub async fn ansible_set_run_server(
    state: State<'_, AppState>,
    project_id: String,
    server: Option<crate::devops_server::RunServer>,
) -> Result<AnsibleProject, String> {
    devops::require(Tool::Ansible)?;
    let store = projects(&state).await?;
    let mut project = store.get::<AnsibleProject>(&project_id).await?;
    project.run_server = server.filter(|s| !s.session_id.trim().is_empty()).map(|mut s| {
        s.folder = s.folder.trim().to_string();
        s
    });
    store.update(&project_id, &project).await?;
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

/// How the project gets its Ansible Vault password.
#[derive(Debug, Clone, serde::Deserialize)]
#[serde(tag = "mode", rename_all = "camelCase")]
pub enum VaultPasswordSetting {
    /// No password: vaulted content will not open.
    None,
    /// Read from a saved credential at run time.
    #[serde(rename_all = "camelCase")]
    Credential { credential_id: String },
    /// Typed in and kept in the project record. `None` keeps the one saved.
    Typed { password: Option<String> },
}

/// Save the project's logins and its Ansible Vault password setting.
#[tauri::command]
pub async fn ansible_update_settings(
    state: State<'_, AppState>,
    project_id: String,
    logins: Vec<logins::AnsibleLogin>,
    vault: VaultPasswordSetting,
) -> Result<AnsibleProject, String> {
    devops::require(Tool::Ansible)?;
    for l in &logins {
        if l.credential_id.trim().is_empty() {
            return Err("Each login needs a saved credential.".into());
        }
        if l.target != logins::LoginTarget::All && l.name.trim().is_empty() {
            return Err("Each login for a host or group needs its name.".into());
        }
    }
    let store = projects(&state).await?;
    let mut project = store.get::<AnsibleProject>(&project_id).await?;
    project.logins = logins
        .into_iter()
        .map(|mut l| {
            l.name = if l.target == logins::LoginTarget::All { String::new() } else { l.name.trim().to_string() };
            l
        })
        .collect();
    match vault {
        VaultPasswordSetting::None => {
            project.vault_password = None;
            project.vault_password_credential = None;
        }
        VaultPasswordSetting::Credential { credential_id } => {
            project.vault_password = None;
            project.vault_password_credential = Some(credential_id);
        }
        VaultPasswordSetting::Typed { password } => {
            project.vault_password_credential = None;
            if let Some(p) = password {
                project.vault_password = Some(p).filter(|p| !p.is_empty());
            }
            if project.vault_password.is_none() {
                return Err("Type the Ansible Vault password.".into());
            }
        }
    }
    store.update(&project_id, &project).await?;
    project.path = here(&project).await.to_string_lossy().to_string();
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

    let dir = here(&project).await;
    // Never make the project's own folder here: a project from another
    // computer names a path that may not exist (or be allowed) on this one.
    if !dir.is_dir() {
        return Err(format!(
            "The project's folder {} is not on this computer. Choose a folder for it in the Sync tab.",
            dir.display()
        ));
    }
    let file_path = project_file(&dir.to_string_lossy(), &filename)?;
    if let Some(parent) = file_path.parent() {
        std::fs::create_dir_all(parent).map_err(|e| format!("Failed to create folder {}: {}", parent.display(), e))?;
    }
    std::fs::write(&file_path, content)
        .map_err(|e| format!("Failed to write {}: {}", file_path.display(), e))
}

const SSHPASS_NOTE: &str = "Password logins need sshpass where Ansible runs, and it was not found. Install it (apt/dnf install sshpass) or use a key.";
const SSHPASS_CHECK: &str = "{ command -v sshpass >/dev/null || echo 'Password logins need sshpass where Ansible runs, and it was not found. Install it (apt/dnf install sshpass) or use a key.' >&2; true; } &&";

/// A file only this user can read.
fn write_private(path: &std::path::Path, body: &str) -> Result<(), String> {
    use std::io::Write;
    let mut opts = std::fs::OpenOptions::new();
    opts.write(true).create_new(true);
    #[cfg(unix)]
    {
        use std::os::unix::fs::OpenOptionsExt;
        opts.mode(0o600);
    }
    let mut f = opts.open(path).map_err(|e| e.to_string())?;
    f.write_all(body.as_bytes()).map_err(|e| e.to_string())
}

/// The run's logins on the remote control node, in a folder of the run's
/// own under the synced project. Returns the folder's absolute path.
async fn stage_remote(
    handle: &crate::ssh::client::SharedHandle,
    remote_dir: &str,
    rid: &str,
    resolved: &[logins::Resolved],
) -> Result<String, String> {
    let dir = crate::ssh::client::exec_on_connection(
        handle,
        &format!("umask 077 && mkdir -p {d}/.reach-run-{r} && cd {d}/.reach-run-{r} && pwd", d = remote_dir, r = rid),
    )
    .await
    .map_err(|e| e.to_string())?
    .trim()
    .to_string();
    if !dir.starts_with('/') || dir.contains('\'') {
        return Err("the remote folder could not be made".into());
    }
    for (name, body) in logins::stage_files(resolved, &dir) {
        engine::write_remote_secret(handle, &format!("'{}/{}'", dir, name), &body).await?;
    }
    Ok(dir)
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
    // The vault password: from its saved credential when the project names
    // one, else the one typed into the project.
    let vault_password = match project.vault_password_credential.as_deref() {
        Some(id) => Some(logins::vault_password_from(&state, id).await?),
        None => project.vault_password.clone().filter(|p| !p.is_empty()),
    };
    // Logins from saved credentials, for the commands that reach hosts. Not
    // for `ansible-inventory --list`, which would print the passwords.
    let uses_logins = !project.logins.is_empty()
        && matches!(request.command, AnsibleCommand::Playbook | AnsibleCommand::SyntaxCheck | AnsibleCommand::AdHoc);
    let inventory = request.inventory_file.clone();
    let resolved = match (uses_logins, inventory.as_ref()) {
        (true, Some(_)) => logins::resolve(&state, &project.logins).await?,
        _ => Vec::new(),
    };
    let logins_skipped = uses_logins && inventory.is_none();
    // A run on the project's server connects with its saved session here,
    // where the app's state is at hand.
    let server = match request.target {
        AnsibleExecutionTarget::Server => {
            let server = project.run_server.as_ref().filter(|s| !s.session_id.is_empty()).ok_or("Choose the server this project runs on first.")?;
            let handle = crate::devops_server::connect(&app_handle, &state, &server.session_id).await?;
            Some((handle, crate::devops_server::folder_expr(server, "ansible", &project.id)))
        }
        _ => None,
    };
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
        if logins_skipped {
            system(&app_handle, &rid, "Saved logins are not used: pick an inventory file for them to join.".to_string());
        }
        let with_logins = |args: Vec<String>, overlay: &str| match inventory.as_deref() {
            Some(inv) => logins::with_overlay(args, inv, overlay),
            None => args,
        };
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
                let (binary, mut args) = runner::build_command_args(&request, pass_arg.as_deref());
                let wsl = matches!(target, AnsibleExecutionTarget::Wsl);
                // WSL sees Windows files as open to everyone, and ssh
                // refuses such a key: the logins are copied into WSL's own
                // /tmp first and removed when the shell exits.
                let wsl_tmp = format!("/tmp/reacher-cm-{}", rid);
                let mut stage_dir = None;
                let mut prelude = None;
                if !resolved.is_empty() {
                    let key_dir = if wsl { wsl_tmp.clone() } else { String::new() };
                    let staged = if wsl {
                        logins::write_local_stage(&logins::stage_files(&resolved, &key_dir))
                    } else {
                        // Local keys sit in the stage folder itself; its
                        // path is known only once it exists.
                        logins::write_local_stage(&[]).and_then(|dir| {
                            for (name, body) in logins::stage_files(&resolved, &dir.to_string_lossy()) {
                                write_private(&dir.join(name), &body)?;
                            }
                            Ok(dir)
                        })
                    };
                    match staged {
                        Ok(dir) => {
                            if wsl {
                                let src = crate::toolchain::detect::windows_to_wsl_path(&dir.to_string_lossy());
                                prelude = Some(format!(
                                    "umask 077 && mkdir -p {t} && cp {s}/* {t}/ && chmod 600 {t}/* && trap 'rm -rf {t}' EXIT && {w}",
                                    t = wsl_tmp,
                                    s = runner::shell_escape(&src),
                                    w = SSHPASS_CHECK,
                                ));
                                args = with_logins(args, &format!("{}/{}", wsl_tmp, logins::OVERLAY_FILE));
                            } else {
                                if logins::needs_sshpass(&resolved) && which::which("sshpass").is_err() {
                                    system(&app_handle, &rid, SSHPASS_NOTE.to_string());
                                }
                                args = with_logins(args, &dir.join(logins::OVERLAY_FILE).to_string_lossy());
                            }
                            stage_dir = Some(dir);
                        }
                        Err(e) => {
                            runner::fail_run(&rid, &app_handle, &format!("Could not stage the saved logins: {}", e));
                            if let Some(p) = pass_file {
                                let _ = std::fs::remove_file(p);
                            }
                            return;
                        }
                    }
                }
                let _ = if wsl {
                    runner::run_wsl(&working_dir, &binary, &args, &rid, &app_handle, prelude.as_deref()).await
                } else {
                    runner::run_local(&working_dir, &binary, &args, &rid, &app_handle).await
                };
                if let Some(p) = pass_file {
                    let _ = std::fs::remove_file(p);
                }
                if let Some(d) = stage_dir {
                    let _ = std::fs::remove_dir_all(d);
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
                let (binary, mut args) = runner::build_command_args(&request, pass_arg.as_deref());
                let mut stage_dir = None;
                if !resolved.is_empty() {
                    match logins::write_local_stage(&logins::stage_files(&resolved, runner::CONTAINER_LOGINS_DIR)) {
                        Ok(dir) => {
                            args = with_logins(args, &format!("{}/{}", runner::CONTAINER_LOGINS_DIR, logins::OVERLAY_FILE));
                            stage_dir = Some(dir);
                        }
                        Err(e) => {
                            runner::fail_run(&rid, &app_handle, &format!("Could not stage the saved logins: {}", e));
                            if let Some(p) = pass_file {
                                let _ = std::fs::remove_file(p);
                            }
                            return;
                        }
                    }
                }
                system(&app_handle, &rid, format!("Running in {} · {}", runtime, engine::EE_IMAGE));
                let mut mounts: Vec<(&std::path::Path, &str)> = Vec::new();
                if let Some(p) = pass_file.as_deref() {
                    mounts.push((p, "/runner/.vault-pass"));
                }
                if let Some(d) = stage_dir.as_deref() {
                    mounts.push((d, runner::CONTAINER_LOGINS_DIR));
                }
                let _ = runner::run_container(&runtime, &working_dir, &binary, &args, &rid, &app_handle, &mounts).await;
                if let Some(p) = pass_file {
                    let _ = std::fs::remove_file(p);
                }
                if let Some(d) = stage_dir {
                    let _ = std::fs::remove_dir_all(d);
                }
            }
            AnsibleExecutionTarget::Ssh { .. } | AnsibleExecutionTarget::Server => {
                // The project goes first, every time: what runs is what is
                // on disk here, not whatever was synced last week.
                let (handle, remote_dir) = if let Some((handle, dir)) = server {
                    // The project's own folder there: only the files a
                    // copy put there are replaced or removed, so what the
                    // server keeps (installed roles, its own files) stays.
                    system(&app_handle, &rid, "Copying the project's files to the server…".to_string());
                    let copied = match engine::collect_project(std::path::Path::new(&working_dir)) {
                        Ok(files) => crate::devops_server::upload(&handle, &dir, &files).await,
                        Err(e) => Err(e),
                    };
                    match copied {
                        Ok((files, bytes)) => system(&app_handle, &rid, format!("Copied {} files ({} KB).", files, bytes.div_ceil(1024))),
                        Err(e) => {
                            runner::fail_run(&rid, &app_handle, &e);
                            return;
                        }
                    }
                    (handle, dir)
                } else {
                    let AnsibleExecutionTarget::Ssh { connection_id } = &target else { return };
                    let handle = {
                        let ssh = ssh_mgr.lock().await;
                        match ssh.get_handle(connection_id) {
                            Ok(h) => h,
                            Err(e) => {
                                runner::fail_run(&rid, &app_handle, &format!("Connection is not open: {}", e));
                                return;
                            }
                        }
                    };
                    system(&app_handle, &rid, "Syncing project to the remote host…".to_string());
                    match engine::sync_project(&handle, std::path::Path::new(&working_dir), &project_id).await {
                        Ok((dir, files, bytes)) => {
                            system(&app_handle, &rid, format!("Synced {} files ({} KB) to {}", files, bytes.div_ceil(1024), dir));
                            (handle, dir)
                        }
                        Err(e) => {
                            runner::fail_run(&rid, &app_handle, &e);
                            return;
                        }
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
                let (binary, mut args) = runner::build_command_args(&request, pass_arg.as_deref());
                let mut stage_dir = None;
                if !resolved.is_empty() {
                    match stage_remote(&handle, &remote_dir, &rid, &resolved).await {
                        Ok(dir) => {
                            args = with_logins(args, &format!("{}/{}", dir, logins::OVERLAY_FILE));
                            stage_dir = Some(dir);
                        }
                        Err(e) => {
                            runner::fail_run(&rid, &app_handle, &format!("Could not stage the saved logins: {}", e));
                            if pass_arg.is_some() {
                                engine::remove_remote_file(&handle, &pass_path).await;
                            }
                            return;
                        }
                    }
                    if logins::needs_sshpass(&resolved)
                        && crate::ssh::client::exec_on_connection(&handle, "command -v sshpass").await.map(|o| o.trim().is_empty()).unwrap_or(true)
                    {
                        system(&app_handle, &rid, SSHPASS_NOTE.to_string());
                    }
                }
                let cmd = if matches!(target, AnsibleExecutionTarget::Server) {
                    runner::server_command(&remote_dir, &binary, &args)
                } else {
                    let escaped: Vec<String> = args.iter().map(|a| runner::shell_escape(a)).collect();
                    format!("cd {} && ANSIBLE_FORCE_COLOR=0 ANSIBLE_NOCOLOR=1 {} {}", remote_dir, binary, escaped.join(" "))
                };
                if let Err(e) = runner::run_on_handle(&handle, &cmd, &rid, &app_handle).await {
                    runner::fail_run(&rid, &app_handle, &e);
                }
                if pass_arg.is_some() {
                    engine::remove_remote_file(&handle, &pass_path).await;
                }
                if let Some(d) = stage_dir {
                    let _ = crate::ssh::client::exec_on_connection(&handle, &format!("rm -rf '{}'", d)).await;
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
