//! Post-quantum key exchange on the server an SSH tab is connected to:
//! check it, limit sshd to the hybrids, test, and take it back. See
//! crate::ssh::pq_server for the steps and their safety nets.

use crate::ssh::client::{exec_on_connection_with_exit_code_timeout, SharedHandle};
use crate::ssh::pq_server::{self, Blocker, PqServerReport, StepResult, VerifyResult};
use crate::state::AppState;

/// Long enough for `sshd -T` under sudo, a reload and two self-logins.
const TIMEOUT: std::time::Duration = std::time::Duration::from_secs(40);

async fn handle(state: &tauri::State<'_, AppState>, connection_id: &str) -> Result<SharedHandle, String> {
    let manager = state.ssh_manager.lock().await;
    manager.get_handle(connection_id).map_err(|e| e.to_string())
}

async fn run(handle: &SharedHandle, command: &str) -> Result<String, String> {
    let (out, err, _) = exec_on_connection_with_exit_code_timeout(handle, command, TIMEOUT).await.map_err(|e| e.to_string())?;
    Ok(if err.trim().is_empty() { out } else { format!("{out}\n{err}") })
}

async fn check(handle: &SharedHandle) -> Result<PqServerReport, String> {
    Ok(pq_server::parse_check(&run(handle, &pq_server::check_command()).await?))
}

/// What the server offers now and what limiting it would write. Reads only.
#[tauri::command]
pub async fn ssh_pq_server_check(state: tauri::State<'_, AppState>, connection_id: String) -> Result<PqServerReport, String> {
    check(&handle(&state, &connection_id).await?).await
}

/// Writes the drop-in, tests it with `sshd -t` and `sshd -T`, and reloads
/// sshd; undone on the server itself if any of that fails. The text is made
/// here from a fresh check, never taken from the page.
#[tauri::command]
pub async fn ssh_pq_server_apply(state: tauri::State<'_, AppState>, connection_id: String) -> Result<StepResult, String> {
    let h = handle(&state, &connection_id).await?;
    let report = check(&h).await?;
    if let Some(b) = report.blockers.first() {
        return Ok(StepResult { ok: false, code: format!("blocked_{}", blocker_code(*b)), detail: String::new() });
    }
    let (Some(content), Some(kex)) = (report.proposed.as_deref(), report.proposed_kex.as_deref()) else {
        return Ok(StepResult { ok: false, code: "blocked_no_pq_support".into(), detail: String::new() });
    };
    let script = pq_server::apply_script(content, kex);
    Ok(pq_server::parse_step(&run(&h, &pq_server::as_root(&script, report.root)).await?))
}

/// Logs in from the server to itself: classical must be refused, the
/// post-quantum list accepted.
#[tauri::command]
pub async fn ssh_pq_server_verify(state: tauri::State<'_, AppState>, connection_id: String) -> Result<VerifyResult, String> {
    let h = handle(&state, &connection_id).await?;
    let report = check(&h).await?;
    let (Some((addr, port)), Some(kex)) = (report.conn.clone(), report.proposed_kex.clone()) else {
        return Ok(VerifyResult { ran: false, classical_refused: false, pq_accepted: false, detail: String::new() });
    };
    Ok(pq_server::parse_verify(&run(&h, &format!("sh -c {}", crate::container::sh_quote(&pq_server::verify_script(&addr, port, &kex)))).await?))
}

/// Puts back what was there before the change and reloads sshd.
#[tauri::command]
pub async fn ssh_pq_server_revert(state: tauri::State<'_, AppState>, connection_id: String) -> Result<StepResult, String> {
    let h = handle(&state, &connection_id).await?;
    let report = check(&h).await?;
    if !report.root && !report.sudo {
        return Ok(StepResult { ok: false, code: "blocked_no_root".into(), detail: String::new() });
    }
    Ok(pq_server::parse_step(&run(&h, &pq_server::as_root(&pq_server::revert_script(), report.root)).await?))
}

/// After a change passed every test: drops the backup of an earlier file.
#[tauri::command]
pub async fn ssh_pq_server_keep(state: tauri::State<'_, AppState>, connection_id: String) -> Result<StepResult, String> {
    let h = handle(&state, &connection_id).await?;
    let report = check(&h).await?;
    let script = format!("echo @@REACHERCM-PQAPPLY\n{}", pq_server::forget_backup_script());
    Ok(pq_server::parse_step(&run(&h, &pq_server::as_root(&script, report.root)).await?))
}

fn blocker_code(b: Blocker) -> &'static str {
    match b {
        Blocker::NoShell => "no_shell",
        Blocker::NotDebian => "not_debian",
        Blocker::NoSshd => "no_sshd",
        Blocker::NoPqSupport => "no_pq_support",
        Blocker::NoDropInDir => "no_drop_in_dir",
        Blocker::NoRoot => "no_root",
    }
}
