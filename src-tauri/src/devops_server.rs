//! Runs of OpenTofu, Terraform and Ansible on a server instead of this
//! computer. A project names one of its saved SSH sessions; the app connects
//! with that session's own login and route when a run needs it, copies the
//! project's files into a folder there and runs the program in it.
//!
//! This is the only way these tools work on a phone or tablet, where
//! nothing can be installed, and a choice on a computer that has them.
//!
//! Connections are kept for a few minutes after their last use, so the side
//! panels (state, outputs, workspaces) don't log in again for every call.

use crate::ssh::client::{exec_on_connection_with_exit_code, exec_with_stdin, HeadlessConnection, SharedHandle};
use crate::state::AppState;
use serde::{Deserialize, Serialize};
use std::collections::HashMap;
use std::sync::{Arc, LazyLock};
use std::time::{Duration, Instant};

/// The server a project runs on.
#[derive(Debug, Clone, Default, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct RunServer {
    /// A saved SSH session.
    pub session_id: String,
    /// The folder there; empty takes `~/.reachercm/<tool>/<project id>`.
    #[serde(default)]
    pub folder: String,
}

/// A connection unused this long is closed.
const IDLE: Duration = Duration::from_secs(10 * 60);

/// The file in a project's server folder that lists the files the app put
/// there, so a file removed from the project is removed there too, and
/// nothing else (state, `.terraform`) is touched.
pub const MANIFEST: &str = ".reachercm-files";

struct Pooled {
    conn: Arc<HeadlessConnection>,
    used: Instant,
}

static POOL: LazyLock<tokio::sync::Mutex<HashMap<String, Pooled>>> = LazyLock::new(|| tokio::sync::Mutex::new(HashMap::new()));

/// A connection to the saved session, reused while it is open.
pub async fn connect(app: &tauri::AppHandle, state: &AppState, session_id: &str) -> Result<SharedHandle, String> {
    {
        let mut pool = POOL.lock().await;
        pool.retain(|_, p| p.used.elapsed() < IDLE);
        if let Some(p) = pool.get_mut(session_id) {
            if !p.conn.handle.lock().await.is_closed() {
                p.used = Instant::now();
                return Ok(p.conn.handle.clone());
            }
            pool.remove(session_id);
        }
    }
    let conn = crate::ipc::ssh_commands::open_saved_headless(app, state, session_id, None).await?;
    let conn = Arc::new(conn);
    let handle = conn.handle.clone();
    POOL.lock().await.insert(session_id.to_string(), Pooled { conn, used: Instant::now() });
    // Close it once it has sat unused for long enough.
    tokio::spawn(async {
        tokio::time::sleep(IDLE + Duration::from_secs(5)).await;
        POOL.lock().await.retain(|_, p| p.used.elapsed() < IDLE);
    });
    Ok(handle)
}

/// Close the pooled connection to a session, if any (after its settings change).
pub async fn forget(session_id: &str) {
    POOL.lock().await.remove(session_id);
}

/// The project's folder on the server, as a shell word: `~/x` and the
/// default folder expand `$HOME`, anything else is quoted as typed.
pub fn folder_expr(server: &RunServer, tool: &str, project_id: &str) -> String {
    let folder = server.folder.trim();
    if folder.is_empty() {
        return format!("\"$HOME\"/.reachercm/{}/{}", tool, safe_id(project_id));
    }
    if folder == "~" {
        return "\"$HOME\"".into();
    }
    if let Some(rest) = folder.strip_prefix("~/") {
        return format!("\"$HOME\"/{}", quote(rest));
    }
    quote(folder)
}

fn safe_id(id: &str) -> String {
    id.chars().filter(|c| c.is_ascii_alphanumeric() || *c == '-' || *c == '_').collect()
}

/// Single-quoted for a POSIX shell.
pub fn quote(s: &str) -> String {
    format!("'{}'", s.replace('\'', "'\\''"))
}

/// A relative path that stays inside the folder.
fn safe_path(p: &str) -> bool {
    !p.is_empty()
        && !p.starts_with('/')
        && !p.contains('\\')
        && !p.contains('\n')
        && p.split('/').all(|part| !part.is_empty() && part != "." && part != "..")
        && p != MANIFEST
}

/// The files as a gzip'd tar, with the manifest that lists them.
pub fn pack(files: &[(String, Vec<u8>)]) -> Result<Vec<u8>, String> {
    let mut gz = flate2::write::GzEncoder::new(Vec::new(), flate2::Compression::default());
    {
        let mut tar = tar::Builder::new(&mut gz);
        let mut names = String::new();
        for (path, data) in files {
            if !safe_path(path) {
                return Err(format!("{} is not a path inside the project", path));
            }
            let mut header = tar::Header::new_gnu();
            header.set_size(data.len() as u64);
            header.set_mode(0o600);
            header.set_cksum();
            tar.append_data(&mut header, path, data.as_slice()).map_err(|e| e.to_string())?;
            names.push_str(path);
            names.push('\n');
        }
        let mut header = tar::Header::new_gnu();
        header.set_size(names.len() as u64);
        header.set_mode(0o600);
        header.set_cksum();
        tar.append_data(&mut header, MANIFEST, names.as_bytes()).map_err(|e| e.to_string())?;
        tar.finish().map_err(|e| e.to_string())?;
    }
    gz.finish().map_err(|e| e.to_string())
}

/// The shell script that unpacks the tar from stdin into `dir`, then removes
/// the files the last copy put there that this one no longer has.
pub fn unpack_script(dir: &str) -> String {
    format!(
        "umask 077 && mkdir -p {d} && cd {d} && \
         if [ -f {m} ]; then mv -f {m} {m}.old; fi && \
         tar xzf - && \
         if [ -f {m}.old ]; then grep -vxF -f {m} {m}.old | while IFS= read -r f; do rm -f -- \"$f\"; done; rm -f {m}.old; fi",
        d = dir,
        m = MANIFEST
    )
}

/// Copy the files into the project's folder on the server. Returns the
/// file count and the bytes sent.
pub async fn upload(handle: &SharedHandle, dir: &str, files: &[(String, Vec<u8>)]) -> Result<(usize, usize), String> {
    let bytes = pack(files)?;
    let size = bytes.len();
    let (code, out) = exec_with_stdin(handle, &unpack_script(dir), bytes).await.map_err(|e| e.to_string())?;
    if code != 0 {
        return Err(format!("Copying the files to the server failed (exit {}): {}", code, out.trim()));
    }
    Ok((files.len(), size))
}

/// What a server has of the programs a tool needs.
#[derive(Debug, Clone, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct ServerTools {
    /// The session's name, for "on <name>".
    pub server: String,
    /// Each program found, with the first line of its version output.
    pub found: Vec<ServerProgram>,
}

#[derive(Debug, Clone, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct ServerProgram {
    pub program: String,
    pub version: String,
}

/// The programs looked for on the server for a tool.
pub fn programs(tool: &str) -> &'static [&'static str] {
    match tool {
        "ansible" => &["ansible-playbook"],
        _ => &["tofu", "terraform"],
    }
}

/// The script that prints `program<TAB>version line` for each program found.
pub fn check_script(programs: &[&str]) -> String {
    programs
        .iter()
        .map(|p| format!("if command -v {p} >/dev/null 2>&1; then printf '{p}\\t%s\\n' \"$({p} --version 2>/dev/null | head -n 1)\"; fi"))
        .collect::<Vec<_>>()
        .join("; ")
}

pub fn parse_check(out: &str) -> Vec<ServerProgram> {
    out.lines()
        .filter_map(|l| l.split_once('\t'))
        .map(|(p, v)| ServerProgram { program: p.trim().to_string(), version: v.trim().to_string() })
        .collect()
}

/// Which programs of `tool` the server has. A login shell, so programs in
/// `~/.local/bin` or set up by a profile are found as they would be in a
/// terminal there.
pub async fn check(app: &tauri::AppHandle, state: &AppState, session_id: &str, tool: &str) -> Result<ServerTools, String> {
    let s = crate::ipc::session_commands::stored_session(state, session_id).await?;
    let handle = connect(app, state, session_id).await?;
    let script = check_script(programs(tool));
    let cmd = format!("sh -lc {}", quote(&script));
    let (out, _, _) = exec_on_connection_with_exit_code(&handle, &cmd).await.map_err(|e| e.to_string())?;
    Ok(ServerTools { server: s.name, found: parse_check(&out) })
}

/// Wrap a command so it runs in a login shell in `dir`: the same PATH a
/// terminal on that server has.
pub fn in_folder(dir: &str, command: &str) -> String {
    format!("sh -lc {}", quote(&format!("cd {} && {}", dir, command)))
}

/// The folder a project on a phone or tablet keeps its files in: inside the
/// app's own storage, since nothing else can be written there.
pub fn device_folder(tool: &str, project_id: &str) -> std::path::PathBuf {
    crate::app_data_dir().join("projects").join(tool).join(safe_id(project_id))
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::io::Read;

    fn server(folder: &str) -> RunServer {
        RunServer { session_id: "s".into(), folder: folder.into() }
    }

    #[test]
    fn folders_expand_home_and_quote_the_rest() {
        assert_eq!(folder_expr(&server(""), "tofu", "p-1"), "\"$HOME\"/.reachercm/tofu/p-1");
        assert_eq!(folder_expr(&server(" "), "tofu", "../x;rm"), "\"$HOME\"/.reachercm/tofu/xrm");
        assert_eq!(folder_expr(&server("~/infra/home lab"), "tofu", "p"), "\"$HOME\"/'infra/home lab'");
        assert_eq!(folder_expr(&server("/srv/it's"), "tofu", "p"), "'/srv/it'\\''s'");
        assert_eq!(folder_expr(&server("~"), "tofu", "p"), "\"$HOME\"");
    }

    #[test]
    fn only_paths_inside_the_project_are_packed() {
        for bad in ["/etc/passwd", "../x", "a/../../x", "a//b", "./a", MANIFEST, "a\nb"] {
            assert!(pack(&[(bad.to_string(), vec![])]).is_err(), "{bad}");
        }
        assert!(pack(&[("modules/vm/main.tf".into(), b"x".to_vec())]).is_ok());
    }

    #[test]
    fn the_tar_holds_the_files_and_their_list() {
        let bytes = pack(&[("main.tf".into(), b"a".to_vec()), ("envs/prod.tfvars".into(), b"b".to_vec())]).unwrap();
        let mut ar = tar::Archive::new(flate2::read::GzDecoder::new(bytes.as_slice()));
        let mut seen = Vec::new();
        for e in ar.entries().unwrap() {
            let mut e = e.unwrap();
            let name = e.path().unwrap().to_string_lossy().to_string();
            let mut body = String::new();
            e.read_to_string(&mut body).unwrap();
            seen.push((name, body));
        }
        assert_eq!(seen[2], (MANIFEST.to_string(), "main.tf\nenvs/prod.tfvars\n".to_string()));
        assert_eq!(seen.len(), 3);
    }

    #[test]
    fn unpacking_removes_only_files_the_last_copy_put_there() {
        // Run the script for real in a temporary folder.
        let dir = std::env::temp_dir().join(format!("reachercm-unpack-{}", uuid::Uuid::new_v4()));
        let d = dir.to_string_lossy().to_string();
        let run = |files: &[(String, Vec<u8>)]| {
            use std::io::Write;
            let mut child = std::process::Command::new("sh")
                .arg("-c")
                .arg(unpack_script(&quote(&d)))
                .stdin(std::process::Stdio::piped())
                .spawn()
                .unwrap();
            child.stdin.take().unwrap().write_all(&pack(files).unwrap()).unwrap();
            assert!(child.wait().unwrap().success());
        };
        run(&[("main.tf".into(), b"1".to_vec()), ("old.tf".into(), b"2".to_vec())]);
        std::fs::write(dir.join("terraform.tfstate"), "state").unwrap();
        run(&[("main.tf".into(), b"3".to_vec())]);
        assert_eq!(std::fs::read_to_string(dir.join("main.tf")).unwrap(), "3");
        assert!(!dir.join("old.tf").exists());
        assert_eq!(std::fs::read_to_string(dir.join("terraform.tfstate")).unwrap(), "state");
        let _ = std::fs::remove_dir_all(&dir);
    }

    #[test]
    fn the_check_lists_what_it_found() {
        let s = check_script(&["tofu", "terraform"]);
        assert!(s.contains("command -v tofu") && s.contains("command -v terraform"));
        let found = parse_check("tofu\tOpenTofu v1.11.4\nnoise\nterraform\tTerraform v1.9.5\n");
        assert_eq!(found.len(), 2);
        assert_eq!(found[1].program, "terraform");
        assert_eq!(found[1].version, "Terraform v1.9.5");
    }
}
