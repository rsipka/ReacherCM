//! Keeping an Ansible project's files in the vault: status, save, get,
//! diff, and where the project lives on this computer. See `ansible::sync`.
//! The `*_for` functions do the work for any `SyncKind`; OpenTofu's
//! commands (`tofu_sync_commands`) use them too.

use std::collections::BTreeMap;

use serde::Serialize;
use tauri::State;

use crate::ansible::sync::{self, FileRecord, FileState, FileStatus, SyncKind};
use crate::ansible::types::AnsibleProject;
use crate::devops::{self, Tool};
use crate::ipc::ansible_commands::{project_file, projects};
use crate::state::AppState;

async fn file_store(state: &AppState, kind: SyncKind) -> Result<crate::devops_projects::ProjectStore<'_>, String> {
    crate::devops_projects::ProjectStore::open(&state.vault_manager, kind.vault(), kind.category()).await
}

/// The project's files as the vault holds them, by path.
async fn remote_files(state: &AppState, kind: SyncKind, project_id: &str) -> Result<BTreeMap<String, (String, FileRecord)>, String> {
    let store = file_store(state, kind).await?;
    let mut out = BTreeMap::new();
    for (id, bytes) in store.records().await? {
        let Ok(rec) = serde_json::from_slice::<FileRecord>(&bytes) else { continue };
        if rec.project_id == project_id && id == sync::record_id_for(kind, project_id, &rec.path) {
            out.insert(rec.path.clone(), (id, rec));
        }
    }
    Ok(out)
}

pub(crate) async fn delete_file_records(state: &AppState, project_id: &str) -> Result<(), String> {
    delete_file_records_for(state, SyncKind::Ansible, project_id).await
}

pub(crate) async fn delete_file_records_for(state: &AppState, kind: SyncKind, project_id: &str) -> Result<(), String> {
    let remote = remote_files(state, kind, project_id).await?;
    let store = file_store(state, kind).await?;
    for (id, _) in remote.values() {
        store.delete(id).await?;
    }
    Ok(())
}

/// How the vault itself syncs with other devices.
#[derive(Serialize)]
#[serde(rename_all = "camelCase")]
pub struct VaultSync {
    /// False when this device keeps its vault to itself.
    pub enabled: bool,
    pub last_sync: Option<i64>,
    pub pending: usize,
    pub last_error: Option<String>,
}

#[derive(Serialize)]
#[serde(rename_all = "camelCase")]
pub struct SyncReport {
    /// The project's folder on this computer.
    pub dir: String,
    pub dir_exists: bool,
    pub files: Vec<FileStatus>,
    /// Files left out: over 1 MB or not text.
    pub skipped: Vec<String>,
    /// Whether anything of this project is in the vault yet.
    pub in_vault: bool,
    pub vault_sync: VaultSync,
}

async fn vault_sync(state: &AppState) -> VaultSync {
    let statuses = state.vault_manager.lock().await.sync_statuses().await;
    VaultSync {
        enabled: !statuses.is_empty(),
        last_sync: statuses.iter().filter_map(|s| s.last_sync).max(),
        pending: statuses.iter().map(|s| s.pending).sum(),
        last_error: statuses.iter().find_map(|s| s.last_error.clone()),
    }
}

struct Snapshot {
    kind: SyncKind,
    project_id: String,
    dir: std::path::PathBuf,
    local: BTreeMap<String, sync::LocalFile>,
    skipped: Vec<String>,
    remote: BTreeMap<String, (String, FileRecord)>,
    base: BTreeMap<String, String>,
    files: Vec<FileStatus>,
}

async fn snapshot(state: &AppState, kind: SyncKind, project_id: &str, recorded: &str) -> Result<Snapshot, String> {
    let dir = sync::project_dir_for(kind, project_id, recorded).await;
    let read_dir = dir.clone();
    let (local, skipped) = tokio::task::spawn_blocking(move || sync::read_local_for(kind, &read_dir))
        .await
        .map_err(|e| e.to_string())?;
    let remote = remote_files(state, kind, project_id).await?;
    let base = sync::local_project_for(kind, project_id).await.base;
    let local_hashes: BTreeMap<String, String> = local.iter().map(|(p, f)| (p.clone(), f.sha256.clone())).collect();
    let remote_hashes: BTreeMap<String, (String, String, String)> = remote
        .iter()
        .map(|(p, (_, r))| (p.clone(), (r.sha256.clone(), r.saved_at.clone(), r.saved_from.clone())))
        .collect();
    let files = sync::classify(&local_hashes, &remote_hashes, &base);
    Ok(Snapshot { kind, project_id: project_id.to_string(), dir, local, skipped, remote, base, files })
}

/// Bring the base in line with what both sides agree on, so a file both
/// sides changed the same way stops being reported.
async fn settle_base(snap: &Snapshot) -> Result<(), String> {
    let mut next = BTreeMap::new();
    for f in &snap.files {
        match f.state {
            FileState::Same => {
                if let Some(l) = snap.local.get(&f.path) {
                    next.insert(f.path.clone(), l.sha256.clone());
                }
            }
            _ => {
                if let Some(b) = snap.base.get(&f.path) {
                    next.insert(f.path.clone(), b.clone());
                }
            }
        }
    }
    if next != snap.base {
        sync::update_local_project_for(snap.kind, &snap.project_id, |p| p.base = next).await?;
    }
    Ok(())
}

/// The recorded folder of an Ansible project.
async fn recorded_path(state: &AppState, project_id: &str) -> Result<String, String> {
    Ok(projects(state).await?.get::<AnsibleProject>(project_id).await?.path)
}

#[tauri::command]
pub async fn ansible_sync_status(state: State<'_, AppState>, project_id: String) -> Result<SyncReport, String> {
    devops::require(Tool::Ansible)?;
    let recorded = recorded_path(&state, &project_id).await?;
    status_for(&state, SyncKind::Ansible, &project_id, &recorded).await
}

pub(crate) async fn status_for(state: &AppState, kind: SyncKind, project_id: &str, recorded: &str) -> Result<SyncReport, String> {
    let snap = snapshot(state, kind, project_id, recorded).await?;
    settle_base(&snap).await?;
    Ok(SyncReport {
        dir: snap.dir.to_string_lossy().to_string(),
        dir_exists: snap.dir.is_dir(),
        in_vault: !snap.remote.is_empty(),
        files: snap.files,
        skipped: snap.skipped,
        vault_sync: vault_sync(state).await,
    })
}

/// The files to act on: the ones named, or else every file changed on the
/// side this action takes from. Conflicts are acted on only when named.
fn pick<'a>(snap: &'a Snapshot, paths: &Option<Vec<String>>, want: FileState) -> Vec<&'a FileStatus> {
    snap.files
        .iter()
        .filter(|f| match paths {
            Some(list) => list.contains(&f.path) && f.state != FileState::Same,
            None => f.state == want,
        })
        .collect()
}

/// Save this folder's version of the files to the vault.
#[tauri::command]
pub async fn ansible_sync_save(
    state: State<'_, AppState>,
    project_id: String,
    paths: Option<Vec<String>>,
) -> Result<usize, String> {
    devops::require(Tool::Ansible)?;
    let recorded = recorded_path(&state, &project_id).await?;
    save_for(&state, SyncKind::Ansible, &project_id, &recorded, paths).await
}

pub(crate) async fn save_for(
    state: &AppState,
    kind: SyncKind,
    project_id: &str,
    recorded: &str,
    paths: Option<Vec<String>>,
) -> Result<usize, String> {
    let project_id = project_id.to_string();
    let snap = snapshot(state, kind, &project_id, recorded).await?;
    if !snap.dir.is_dir() {
        return Err("The project's folder is not on this computer.".into());
    }
    let chosen = pick(&snap, &paths, FileState::Outgoing);
    let now = chrono::Utc::now().to_rfc3339_opts(chrono::SecondsFormat::Secs, true);
    let device = sync::device_label();
    let mut base_updates: Vec<(String, Option<String>)> = Vec::new();
    {
        let store = file_store(state, kind).await?;
        for f in &chosen {
            let id = sync::record_id_for(kind, &project_id, &f.path);
            match snap.local.get(&f.path) {
                Some(local) => {
                    let rec = FileRecord {
                        project_id: project_id.clone(),
                        path: f.path.clone(),
                        sha256: local.sha256.clone(),
                        content: local.content.clone(),
                        saved_at: now.clone(),
                        saved_from: device.clone(),
                    };
                    store.put(&id, &rec).await?;
                    base_updates.push((f.path.clone(), Some(local.sha256.clone())));
                }
                None => {
                    if snap.remote.contains_key(&f.path) {
                        store.delete(&id).await?;
                    }
                    base_updates.push((f.path.clone(), None));
                }
            }
        }
    }
    apply_base(kind, &project_id, base_updates).await?;
    crate::vault::manager::request_sync();
    Ok(chosen.len())
}

/// Write the vault's version of the files into this folder.
#[tauri::command]
pub async fn ansible_sync_get(
    state: State<'_, AppState>,
    project_id: String,
    paths: Option<Vec<String>>,
) -> Result<usize, String> {
    devops::require(Tool::Ansible)?;
    let recorded = recorded_path(&state, &project_id).await?;
    get_for(&state, SyncKind::Ansible, &project_id, &recorded, paths).await
}

pub(crate) async fn get_for(
    state: &AppState,
    kind: SyncKind,
    project_id: &str,
    recorded: &str,
    paths: Option<Vec<String>>,
) -> Result<usize, String> {
    let snap = snapshot(state, kind, project_id, recorded).await?;
    let chosen = pick(&snap, &paths, FileState::Incoming);
    let dir = snap.dir.to_string_lossy().to_string();
    std::fs::create_dir_all(&snap.dir).map_err(|e| format!("Could not create {}: {}", dir, e))?;
    let mut base_updates = Vec::new();
    for f in &chosen {
        let target = project_file(&dir, &f.path)?;
        match snap.remote.get(&f.path) {
            Some((_, rec)) => {
                if let Some(parent) = target.parent() {
                    std::fs::create_dir_all(parent).map_err(|e| e.to_string())?;
                }
                std::fs::write(&target, &rec.content).map_err(|e| format!("{}: {}", f.path, e))?;
                base_updates.push((f.path.clone(), Some(rec.sha256.clone())));
            }
            None => {
                if target.is_file() {
                    std::fs::remove_file(&target).map_err(|e| format!("{}: {}", f.path, e))?;
                }
                base_updates.push((f.path.clone(), None));
            }
        }
    }
    apply_base(kind, project_id, base_updates).await?;
    Ok(chosen.len())
}

async fn apply_base(kind: SyncKind, project_id: &str, updates: Vec<(String, Option<String>)>) -> Result<(), String> {
    if updates.is_empty() {
        return Ok(());
    }
    sync::update_local_project_for(kind, project_id, |p| {
        for (path, hash) in updates {
            match hash {
                Some(h) => {
                    p.base.insert(path, h);
                }
                None => {
                    p.base.remove(&path);
                }
            }
        }
    })
    .await
}

#[derive(Serialize)]
#[serde(rename_all = "camelCase")]
pub struct FileDiff {
    pub local: Option<String>,
    pub remote: Option<String>,
}

/// Both versions of one file, for a diff.
#[tauri::command]
pub async fn ansible_sync_diff(state: State<'_, AppState>, project_id: String, path: String) -> Result<FileDiff, String> {
    devops::require(Tool::Ansible)?;
    let recorded = recorded_path(&state, &project_id).await?;
    diff_for(&state, SyncKind::Ansible, &project_id, &recorded, &path).await
}

pub(crate) async fn diff_for(state: &AppState, kind: SyncKind, project_id: &str, recorded: &str, path: &str) -> Result<FileDiff, String> {
    let dir = sync::project_dir_for(kind, project_id, recorded).await;
    let local = std::fs::read_to_string(project_file(&dir.to_string_lossy(), path)?).ok();
    let remote = remote_files(state, kind, project_id).await?.remove(path).map(|(_, r)| r.content);
    Ok(FileDiff { local, remote })
}

/// Where the project lives on this computer, for a project made on
/// another one. The folder is created when missing.
#[tauri::command]
pub async fn ansible_set_project_dir(state: State<'_, AppState>, project_id: String, dir: String) -> Result<(), String> {
    devops::require(Tool::Ansible)?;
    let recorded = recorded_path(&state, &project_id).await?;
    set_dir_for(SyncKind::Ansible, &project_id, &recorded, dir).await
}

pub(crate) async fn set_dir_for(kind: SyncKind, project_id: &str, recorded: &str, dir: String) -> Result<(), String> {
    if dir.trim().is_empty() {
        return Err("Choose a folder.".into());
    }
    std::fs::create_dir_all(&dir).map_err(|e| format!("Could not create {}: {}", dir, e))?;
    let same_as_recorded = dir == recorded;
    // A new folder starts with no agreed versions: what is in it is compared
    // with the vault afresh.
    sync::update_local_project_for(kind, project_id, |p| {
        p.dir = if same_as_recorded { None } else { Some(dir.clone()) };
        p.base.clear();
    })
    .await
}

/// Sync the vault with the other devices now, then report.
#[tauri::command]
pub async fn ansible_sync_vault_now(state: State<'_, AppState>, app: tauri::AppHandle) -> Result<(), String> {
    devops::require(Tool::Ansible)?;
    vault_now(&state, &app).await
}

pub(crate) async fn vault_now(state: &AppState, app: &tauri::AppHandle) -> Result<(), String> {
    let (changed, failed) = crate::vault::manager::sync_vaults(&state.vault_manager, None, false).await;
    for id in changed {
        let _ = tauri::Emitter::emit(app, "vault-synced", id);
    }
    let _ = tauri::Emitter::emit(app, "vault-sync-status", ());
    match failed.into_iter().next() {
        Some((_, e)) => Err(e.to_string()),
        None => Ok(()),
    }
}
