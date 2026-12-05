//! An Ansible project's files, kept in the vault so the project opens on
//! another computer.
//!
//! The folder on disk is where a person edits; the vault holds the copy
//! that travels. Nothing moves on its own: *Save to vault* sends local
//! changes, *Get from vault* brings changes made elsewhere. To tell which
//! side changed a file, each device remembers the version both sides had
//! when they last agreed (the base), like git's merge base:
//!
//! - local = vault → in sync
//! - local = base, vault ≠ base → changed in the vault (incoming)
//! - vault = base, local ≠ base → changed here (outgoing)
//! - otherwise → changed on both sides (conflict)
//!
//! A file is one vault record. Its id and name are derived from the
//! project and a hash of the path, so neither the path nor the content is
//! readable outside the encrypted payload.
//!
//! OpenTofu/Terraform projects keep their files the same way; `SyncKind`
//! says whose files, vault and device state a call is about.

use serde::{Deserialize, Serialize};
use sha2::{Digest, Sha256};
use std::collections::{BTreeMap, BTreeSet};
use std::path::{Path, PathBuf};

/// The vault category of file records.
pub const FILE_CATEGORY: &str = "ansible_file";

/// Whose project files: each kind has its own vault, record category,
/// record ids and device state file.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum SyncKind {
    Ansible,
    Tofu,
}

impl SyncKind {
    pub fn category(self) -> &'static str {
        match self {
            SyncKind::Ansible => FILE_CATEGORY,
            SyncKind::Tofu => "tofu_file",
        }
    }

    pub fn vault(self) -> &'static str {
        match self {
            SyncKind::Ansible => crate::vault::manager::ANSIBLE_PROJECTS_VAULT,
            SyncKind::Tofu => crate::vault::manager::TOFU_PROJECTS_VAULT,
        }
    }

    fn id_prefix(self) -> &'static str {
        match self {
            SyncKind::Ansible => "af",
            SyncKind::Tofu => "tf",
        }
    }

    fn state_file(self) -> &'static str {
        match self {
            SyncKind::Ansible => "ansible-sync.json",
            SyncKind::Tofu => "tofu-sync.json",
        }
    }

    /// The project's files as the file list shows them.
    pub fn list_files(self, dir: &Path) -> Vec<String> {
        match self {
            SyncKind::Ansible => crate::ipc::ansible_commands::list_project_files(dir),
            SyncKind::Tofu => crate::tofu::project::list_project_files(dir),
        }
    }
}

/// Files over this size stay on this device; a project is text.
pub const MAX_FILE_BYTES: u64 = 1024 * 1024;

pub fn sha256_hex(bytes: &[u8]) -> String {
    let digest = Sha256::digest(bytes);
    digest.iter().map(|b| format!("{:02x}", b)).collect()
}

/// The record id of one project file.
pub fn record_id(project_id: &str, path: &str) -> String {
    record_id_for(SyncKind::Ansible, project_id, path)
}

pub fn record_id_for(kind: SyncKind, project_id: &str, path: &str) -> String {
    format!("{}-{}-{}", kind.id_prefix(), project_id, &sha256_hex(path.as_bytes())[..32])
}

/// One file as the vault holds it.
#[derive(Debug, Clone, Serialize, Deserialize, PartialEq)]
#[serde(rename_all = "camelCase")]
pub struct FileRecord {
    pub project_id: String,
    pub path: String,
    pub sha256: String,
    pub content: String,
    /// RFC 3339, when it was saved to the vault.
    pub saved_at: String,
    /// The computer it was saved from, as a person would name it.
    #[serde(default)]
    pub saved_from: String,
}

/// Where a file stands between this folder and the vault.
#[derive(Debug, Clone, Copy, Serialize, PartialEq, Eq)]
#[serde(rename_all = "camelCase")]
pub enum FileState {
    Same,
    Outgoing,
    Incoming,
    Conflict,
}

/// What happened to a file on one side since the base.
#[derive(Debug, Clone, Copy, Serialize, PartialEq, Eq)]
#[serde(rename_all = "camelCase")]
pub enum Change {
    Added,
    Modified,
    Deleted,
}

#[derive(Debug, Clone, Serialize, PartialEq)]
#[serde(rename_all = "camelCase")]
pub struct FileStatus {
    pub path: String,
    pub state: FileState,
    pub local_change: Option<Change>,
    pub remote_change: Option<Change>,
    /// When the vault's copy was saved, and from where.
    pub saved_at: Option<String>,
    pub saved_from: Option<String>,
}

fn change(now: Option<&str>, base: Option<&str>) -> Option<Change> {
    match (base, now) {
        (None, None) => None,
        (None, Some(_)) => Some(Change::Added),
        (Some(_), None) => Some(Change::Deleted),
        (Some(b), Some(n)) if b == n => None,
        (Some(_), Some(_)) => Some(Change::Modified),
    }
}

/// Compare the folder (`local`: path → hash), the vault (`remote`) and the
/// last agreed versions (`base`). Files in sync are listed too.
pub fn classify(
    local: &BTreeMap<String, String>,
    remote: &BTreeMap<String, (String, String, String)>,
    base: &BTreeMap<String, String>,
) -> Vec<FileStatus> {
    let paths: BTreeSet<&String> = local.keys().chain(remote.keys()).chain(base.keys()).collect();
    let mut out = Vec::new();
    for path in paths {
        let l = local.get(path).map(String::as_str);
        let r = remote.get(path).map(|(h, _, _)| h.as_str());
        let b = base.get(path).map(String::as_str);
        if l.is_none() && r.is_none() {
            // Gone on both sides: nothing to show; the base entry is dropped.
            continue;
        }
        let state = if l == r {
            FileState::Same
        } else if l == b {
            FileState::Incoming
        } else if r == b {
            FileState::Outgoing
        } else {
            FileState::Conflict
        };
        let (local_change, remote_change) = if state == FileState::Same {
            (None, None)
        } else {
            (change(l, b), change(r, b))
        };
        out.push(FileStatus {
            path: path.clone(),
            state,
            local_change,
            remote_change,
            saved_at: remote.get(path).map(|(_, at, _)| at.clone()),
            saved_from: remote.get(path).map(|(_, _, from)| from.clone()).filter(|s| !s.is_empty()),
        });
    }
    out
}

// ---- This device's own state -------------------------------------------------

/// Per project, on this device only: where its folder is here, and the
/// versions this folder and the vault last agreed on.
#[derive(Debug, Clone, Default, Serialize, Deserialize, PartialEq)]
#[serde(rename_all = "camelCase")]
pub struct LocalProject {
    /// The folder on this computer, when it is not the one the project was
    /// made with (a project made elsewhere and downloaded here).
    #[serde(default)]
    pub dir: Option<String>,
    #[serde(default)]
    pub base: BTreeMap<String, String>,
}

#[derive(Debug, Clone, Default, Serialize, Deserialize)]
pub struct LocalState {
    #[serde(default)]
    pub projects: BTreeMap<String, LocalProject>,
}

static STATE_LOCK: tokio::sync::Mutex<()> = tokio::sync::Mutex::const_new(());

fn state_path(kind: SyncKind) -> PathBuf {
    crate::app_data_dir().join(kind.state_file())
}

pub fn read_state_from(path: &Path) -> LocalState {
    std::fs::read(path)
        .ok()
        .and_then(|b| serde_json::from_slice(&b).ok())
        .unwrap_or_default()
}

pub fn write_state_to(path: &Path, state: &LocalState) -> Result<(), String> {
    if let Some(dir) = path.parent() {
        std::fs::create_dir_all(dir).map_err(|e| e.to_string())?;
    }
    let bytes = serde_json::to_vec_pretty(state).map_err(|e| e.to_string())?;
    let tmp = path.with_extension("json.tmp");
    crate::vault::private_fs::write(&tmp, &bytes).map_err(|e| e.to_string())?;
    std::fs::rename(&tmp, path).map_err(|e| e.to_string())
}

/// This device's state of one project.
pub async fn local_project(project_id: &str) -> LocalProject {
    local_project_for(SyncKind::Ansible, project_id).await
}

pub async fn local_project_for(kind: SyncKind, project_id: &str) -> LocalProject {
    let _g = STATE_LOCK.lock().await;
    read_state_from(&state_path(kind)).projects.get(project_id).cloned().unwrap_or_default()
}

/// Change this device's state of one project.
pub async fn update_local_project(project_id: &str, f: impl FnOnce(&mut LocalProject)) -> Result<(), String> {
    update_local_project_for(SyncKind::Ansible, project_id, f).await
}

pub async fn update_local_project_for(kind: SyncKind, project_id: &str, f: impl FnOnce(&mut LocalProject)) -> Result<(), String> {
    let _g = STATE_LOCK.lock().await;
    let path = state_path(kind);
    let mut state = read_state_from(&path);
    let entry = state.projects.entry(project_id.to_string()).or_default();
    f(entry);
    write_state_to(&path, &state)
}

pub async fn forget_local_project(project_id: &str) {
    forget_local_project_for(SyncKind::Ansible, project_id).await
}

pub async fn forget_local_project_for(kind: SyncKind, project_id: &str) {
    let _g = STATE_LOCK.lock().await;
    let path = state_path(kind);
    let mut state = read_state_from(&path);
    if state.projects.remove(project_id).is_some() {
        let _ = write_state_to(&path, &state);
    }
}

/// The project's folder on this computer.
pub async fn project_dir(project_id: &str, recorded: &str) -> PathBuf {
    project_dir_for(SyncKind::Ansible, project_id, recorded).await
}

pub async fn project_dir_for(kind: SyncKind, project_id: &str, recorded: &str) -> PathBuf {
    match local_project_for(kind, project_id).await.dir {
        Some(d) => PathBuf::from(d),
        None => crate::ssh::client::expand_tilde(recorded),
    }
}

// ---- The folder ----------------------------------------------------------------

/// A text file of the project as it is on disk now.
pub struct LocalFile {
    pub sha256: String,
    pub content: String,
}

/// The project's syncable files: what the file list shows, as text, up to
/// the size limit. Returns the files and the paths left out for size or
/// for not being text.
pub fn read_local(dir: &Path) -> (BTreeMap<String, LocalFile>, Vec<String>) {
    read_local_for(SyncKind::Ansible, dir)
}

pub fn read_local_for(kind: SyncKind, dir: &Path) -> (BTreeMap<String, LocalFile>, Vec<String>) {
    let mut files = BTreeMap::new();
    let mut skipped = Vec::new();
    if !dir.is_dir() {
        return (files, skipped);
    }
    for rel in kind.list_files(dir) {
        let path = dir.join(&rel);
        let too_big = std::fs::metadata(&path).map(|m| m.len() > MAX_FILE_BYTES).unwrap_or(true);
        if too_big {
            skipped.push(rel);
            continue;
        }
        match std::fs::read(&path).map(String::from_utf8) {
            Ok(Ok(content)) => {
                files.insert(rel, LocalFile { sha256: sha256_hex(content.as_bytes()), content });
            }
            _ => skipped.push(rel),
        }
    }
    (files, skipped)
}

/// A computer name for "saved from", without the user's name.
pub fn device_label() -> String {
    hostname_label().unwrap_or_else(|| std::env::consts::OS.to_string())
}

fn hostname_label() -> Option<String> {
    #[cfg(unix)]
    {
        let out = std::process::Command::new("hostname").output().ok()?;
        let s = String::from_utf8(out.stdout).ok()?.trim().to_string();
        if !s.is_empty() {
            return Some(s);
        }
    }
    std::env::var("COMPUTERNAME").ok().filter(|s| !s.is_empty())
}

#[cfg(test)]
mod tests {
    use super::*;

    fn m(pairs: &[(&str, &str)]) -> BTreeMap<String, String> {
        pairs.iter().map(|(k, v)| (k.to_string(), v.to_string())).collect()
    }

    fn r(pairs: &[(&str, &str)]) -> BTreeMap<String, (String, String, String)> {
        pairs
            .iter()
            .map(|(k, v)| (k.to_string(), (v.to_string(), "2026-12-05T00:00:00Z".into(), "laptop".into())))
            .collect()
    }

    fn states(v: &[FileStatus]) -> Vec<(String, FileState, Option<Change>, Option<Change>)> {
        v.iter().map(|s| (s.path.clone(), s.state, s.local_change, s.remote_change)).collect()
    }

    #[test]
    fn classifies_both_sides_against_the_base() {
        let base = m(&[("same", "1"), ("mine", "1"), ("theirs", "1"), ("both", "1"), ("gone_here", "1"), ("gone_there", "1"), ("gone_both", "1")]);
        let local = m(&[("same", "1"), ("mine", "2"), ("theirs", "1"), ("both", "2"), ("gone_there", "1"), ("new_here", "9")]);
        let remote = r(&[("same", "1"), ("mine", "1"), ("theirs", "3"), ("both", "3"), ("gone_here", "1"), ("new_there", "8")]);
        let got = states(&classify(&local, &remote, &base));
        use Change::*;
        use FileState::*;
        let want = vec![
            ("both".to_string(), Conflict, Some(Modified), Some(Modified)),
            ("gone_here".to_string(), Outgoing, Some(Deleted), None),
            ("gone_there".to_string(), Incoming, None, Some(Deleted)),
            ("mine".to_string(), Outgoing, Some(Modified), None),
            ("new_here".to_string(), Outgoing, Some(Added), None),
            ("new_there".to_string(), Incoming, None, Some(Added)),
            ("same".to_string(), Same, None, None),
            ("theirs".to_string(), Incoming, None, Some(Modified)),
        ];
        assert_eq!(got, want);
    }

    #[test]
    fn the_same_file_made_on_both_sides_is_in_sync() {
        let got = classify(&m(&[("a", "1")]), &r(&[("a", "1")]), &BTreeMap::new());
        assert_eq!(got[0].state, FileState::Same);
        let got = classify(&m(&[("a", "1")]), &r(&[("a", "2")]), &BTreeMap::new());
        assert_eq!(got[0].state, FileState::Conflict);
        assert_eq!((got[0].local_change, got[0].remote_change), (Some(Change::Added), Some(Change::Added)));
    }

    #[test]
    fn tofu_record_ids_differ_from_ansible_ones() {
        assert_eq!(record_id("p", "main.tf"), record_id_for(SyncKind::Ansible, "p", "main.tf"));
        assert!(record_id_for(SyncKind::Tofu, "p", "main.tf").starts_with("tf-p-"));
    }

    #[test]
    fn record_ids_hide_the_path_and_are_stable() {
        let a = record_id("p1", "host_vars/db.example.com.yml");
        assert_eq!(a, record_id("p1", "host_vars/db.example.com.yml"));
        assert_ne!(a, record_id("p2", "host_vars/db.example.com.yml"));
        assert!(!a.contains("example"));
    }

    #[test]
    fn local_state_round_trips() {
        let path = std::env::temp_dir().join(format!("reach-ansible-sync-{}.json", uuid::Uuid::new_v4()));
        let mut s = LocalState::default();
        s.projects.insert("p".into(), LocalProject { dir: Some("/x".into()), base: m(&[("a", "1")]) });
        write_state_to(&path, &s).unwrap();
        let back = read_state_from(&path);
        std::fs::remove_file(&path).ok();
        assert_eq!(back.projects.get("p"), s.projects.get("p"));
        assert!(read_state_from(Path::new("/nonexistent/x.json")).projects.is_empty());
    }

    #[test]
    fn reads_text_files_and_skips_the_rest() {
        let dir = std::env::temp_dir().join(format!("reach-ansible-read-{}", uuid::Uuid::new_v4()));
        std::fs::create_dir_all(&dir).unwrap();
        std::fs::write(dir.join("site.yml"), "---\n").unwrap();
        std::fs::write(dir.join("bin.yml"), [0xff, 0xfe, 0x00]).unwrap();
        let (files, skipped) = read_local(&dir);
        std::fs::remove_dir_all(&dir).ok();
        assert_eq!(files.keys().collect::<Vec<_>>(), vec!["site.yml"]);
        assert_eq!(files["site.yml"].sha256, sha256_hex(b"---\n"));
        assert_eq!(skipped, vec!["bin.yml"]);
    }
}
