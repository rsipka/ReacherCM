//! Bring files into an Ansible project: copied from this computer, or from
//! a Git repository (a shallow clone whose files are copied in, without its
//! history). Nothing already in the project is overwritten: a file that
//! exists is left as it is and reported.

use std::path::{Path, PathBuf};

use serde::Serialize;
use tauri::State;

use crate::ansible::types::AnsibleProject;
use crate::devops::{self, Tool};
use crate::ipc::ansible_commands::{here, project_file, projects};
use crate::state::AppState;

/// Enough for any playbook collection; stops a mistaken pick of a home folder.
const MAX_FILES: usize = 10_000;
const MAX_BYTES: u64 = 200 * 1024 * 1024;

#[derive(Debug, Default, Serialize, PartialEq)]
#[serde(rename_all = "camelCase")]
pub struct ImportReport {
    /// Files copied, as paths in the project.
    pub copied: Vec<String>,
    /// Files left out because the project already has them.
    pub existing: Vec<String>,
}

/// The project folder, which must exist here, and the folder inside it to
/// import into (empty: the top).
async fn target(state: &AppState, project_id: &str, into: &str) -> Result<(PathBuf, PathBuf), String> {
    let project = projects(state).await?.get::<AnsibleProject>(project_id).await?;
    let dir = here(&project).await;
    if !dir.is_dir() {
        return Err(format!(
            "The project's folder {} is not on this computer. Choose a folder for it in the Sync tab.",
            dir.display()
        ));
    }
    let into = into.trim().trim_matches('/');
    let dest = if into.is_empty() { dir.clone() } else { project_file(&dir.to_string_lossy(), into)? };
    Ok((dir, dest))
}

struct Copy<'a> {
    root: &'a Path,
    report: ImportReport,
    files: usize,
    bytes: u64,
}

impl Copy<'_> {
    /// `src` (a file or a folder) into the folder `dest`, keeping its name
    /// when `keep_name`, else its contents straight into `dest`.
    fn copy(&mut self, src: &Path, dest: &Path, keep_name: bool) -> Result<(), String> {
        let meta = std::fs::symlink_metadata(src).map_err(|e| format!("{}: {}", src.display(), e))?;
        let to = if keep_name {
            dest.join(src.file_name().ok_or_else(|| format!("{}: no name", src.display()))?)
        } else {
            dest.to_path_buf()
        };
        if meta.file_type().is_symlink() {
            return Ok(());
        }
        if meta.is_dir() {
            std::fs::create_dir_all(&to).map_err(|e| format!("{}: {}", to.display(), e))?;
            let mut entries: Vec<_> = std::fs::read_dir(src)
                .map_err(|e| format!("{}: {}", src.display(), e))?
                .filter_map(|e| e.ok())
                .collect();
            entries.sort_by_key(|e| e.file_name());
            for entry in entries {
                if entry.file_name() == ".git" {
                    continue;
                }
                self.copy(&entry.path(), &to, true)?;
            }
            return Ok(());
        }
        let rel = to.strip_prefix(self.root).unwrap_or(&to).to_string_lossy().replace('\\', "/");
        if to.exists() {
            self.report.existing.push(rel);
            return Ok(());
        }
        self.files += 1;
        self.bytes += meta.len();
        if self.files > MAX_FILES || self.bytes > MAX_BYTES {
            return Err(format!(
                "Stopped: more than {} files or {} MB. Pick a smaller folder.",
                MAX_FILES,
                MAX_BYTES / 1024 / 1024
            ));
        }
        if let Some(parent) = to.parent() {
            std::fs::create_dir_all(parent).map_err(|e| format!("{}: {}", parent.display(), e))?;
        }
        std::fs::copy(src, &to).map_err(|e| format!("{}: {}", to.display(), e))?;
        self.report.copied.push(rel);
        Ok(())
    }
}

/// Copy `sources` into `dest` under the project `root`.
pub fn import_paths(root: &Path, dest: &Path, sources: &[PathBuf]) -> Result<ImportReport, String> {
    let mut c = Copy { root, report: ImportReport::default(), files: 0, bytes: 0 };
    for src in sources {
        if src.starts_with(root) {
            return Err(format!("{} is already in the project.", src.display()));
        }
        c.copy(src, dest, true)?;
    }
    Ok(c.report)
}

/// The contents of the folder `src` straight into `dest`.
fn import_contents(root: &Path, dest: &Path, src: &Path) -> Result<ImportReport, String> {
    let mut c = Copy { root, report: ImportReport::default(), files: 0, bytes: 0 };
    c.copy(src, dest, false)?;
    Ok(c.report)
}

/// A clone URL git may be given: https, ssh, or scp-like `user@host:path`.
/// Never an option (`-…`), a local path or `ext::`.
pub fn valid_git_url(url: &str) -> bool {
    let u = url.trim();
    if u.is_empty() || u.starts_with('-') || u.chars().any(char::is_whitespace) {
        return false;
    }
    if u.starts_with("https://") || u.starts_with("http://") || u.starts_with("ssh://") {
        return true;
    }
    // scp-like: user@host:path
    match (u.find('@'), u.find(':')) {
        (Some(at), Some(colon)) => at > 0 && colon > at + 1 && !u.contains("::"),
        _ => false,
    }
}

#[tauri::command]
pub async fn ansible_import_paths(
    state: State<'_, AppState>,
    project_id: String,
    paths: Vec<String>,
    into: String,
) -> Result<ImportReport, String> {
    devops::require(Tool::Ansible)?;
    let (root, dest) = target(&state, &project_id, &into).await?;
    let sources: Vec<PathBuf> = paths.into_iter().map(PathBuf::from).collect();
    tokio::task::spawn_blocking(move || import_paths(&root, &dest, &sources))
        .await
        .map_err(|e| e.to_string())?
}

/// The files of a Git repository (its default branch, or `branch`), copied
/// into the project without the repository's history.
#[tauri::command]
pub async fn ansible_import_git(
    state: State<'_, AppState>,
    project_id: String,
    url: String,
    branch: Option<String>,
    into: String,
) -> Result<ImportReport, String> {
    devops::require(Tool::Ansible)?;
    if !valid_git_url(&url) {
        return Err("Use an https:// or ssh:// address, or user@host:path.".into());
    }
    let branch = branch.map(|b| b.trim().to_string()).filter(|b| !b.is_empty());
    if branch.as_deref().is_some_and(|b| b.starts_with('-') || b.chars().any(char::is_whitespace)) {
        return Err("That branch name is not valid.".into());
    }
    let (root, dest) = target(&state, &project_id, &into).await?;
    which::which("git").map_err(|_| "Git is not installed on this computer.".to_string())?;
    let tmp = crate::app_data_dir().join("tmp").join(format!("git-{}", uuid::Uuid::new_v4()));
    tokio::task::spawn_blocking(move || {
        if let Some(parent) = tmp.parent() {
            std::fs::create_dir_all(parent).map_err(|e| e.to_string())?;
        }
        let mut cmd = crate::ansible::engine::silent("git");
        cmd.args(["clone", "--depth", "1", "--quiet"]);
        if let Some(b) = &branch {
            cmd.args(["--branch", b]);
        }
        cmd.arg("--").arg(url.trim()).arg(&tmp).env("GIT_TERMINAL_PROMPT", "0");
        let out = cmd.output().map_err(|e| format!("git: {}", e))?;
        let result = if out.status.success() {
            import_contents(&root, &dest, &tmp)
        } else {
            Err(format!("git clone failed: {}", String::from_utf8_lossy(&out.stderr).trim()))
        };
        let _ = std::fs::remove_dir_all(&tmp);
        result
    })
    .await
    .map_err(|e| e.to_string())?
}

/// Search Ansible Galaxy. `kind`: "role" or "collection".
#[tauri::command]
pub async fn ansible_galaxy_search(kind: String, query: String) -> Result<Vec<crate::ansible::galaxy::GalaxyItem>, String> {
    devops::require(Tool::Ansible)?;
    let q = query.trim();
    if q.is_empty() {
        return Ok(Vec::new());
    }
    let client = crate::http::client_builder()
        .timeout(std::time::Duration::from_secs(20))
        .build()
        .map_err(|e| e.to_string())?;
    match kind.as_str() {
        "role" => crate::ansible::galaxy::search_roles(&client, q).await,
        "collection" => crate::ansible::galaxy::search_collections(&client, q).await,
        _ => Err("Unknown kind".into()),
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn git_urls_are_checked() {
        assert!(valid_git_url("https://github.com/example/playbooks.git"));
        assert!(valid_git_url("git@github.com:example/playbooks.git"));
        assert!(valid_git_url("ssh://git@example.com/x.git"));
        assert!(!valid_git_url("--upload-pack=touch /tmp/x"));
        assert!(!valid_git_url("/etc"));
        assert!(!valid_git_url("ext::sh -c touch"));
        assert!(!valid_git_url("file:///etc"));
        assert!(!valid_git_url(""));
    }

    #[test]
    fn copies_without_overwriting_and_skips_git() {
        let base = std::env::temp_dir().join(format!("reach-ansible-import-{}", uuid::Uuid::new_v4()));
        let src = base.join("src/roles-pack");
        let root = base.join("project");
        for (p, body) in [("site.yml", "new"), ("roles/web/tasks/main.yml", "---"), (".git/config", "x")] {
            let f = src.join(p);
            std::fs::create_dir_all(f.parent().unwrap()).unwrap();
            std::fs::write(f, body).unwrap();
        }
        std::fs::create_dir_all(root.join("roles-pack")).unwrap();
        std::fs::write(root.join("roles-pack/site.yml"), "mine").unwrap();
        let r = import_paths(&root, &root, std::slice::from_ref(&src)).unwrap();
        assert_eq!(r.copied, vec!["roles-pack/roles/web/tasks/main.yml"]);
        assert_eq!(r.existing, vec!["roles-pack/site.yml"]);
        assert_eq!(std::fs::read_to_string(root.join("roles-pack/site.yml")).unwrap(), "mine");
        assert!(!root.join("roles-pack/.git").exists());
        assert!(import_paths(&root, &root, &[root.join("roles-pack")]).is_err());
        std::fs::remove_dir_all(&base).ok();
    }
}
