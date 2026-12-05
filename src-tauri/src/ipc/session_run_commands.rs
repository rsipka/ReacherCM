//! Run one command on a saved SSH session without opening a tab: the
//! "Run on tagged sessions" dialog calls this once per session, a few at a
//! time, and shows each answer as it comes. The session's own login and
//! route are used, as for a tunnel; nothing is kept afterwards.

use crate::ipc::ssh_commands::open_saved_headless;
use crate::ssh::client::exec_on_connection_with_exit_code_timeout;
use crate::state::AppState;
use serde::Serialize;
use tauri::State;

/// Output kept per stream; the rest is cut, with a note.
const MAX_OUTPUT: usize = 64 * 1024;
/// A command that prints nothing for this long is given up on.
const IDLE: std::time::Duration = std::time::Duration::from_secs(120);

#[derive(Debug, Serialize, PartialEq)]
#[serde(rename_all = "camelCase")]
pub struct RunOutcome {
    /// The command's exit code; -1 when it never reported one.
    pub exit_code: i32,
    pub stdout: String,
    pub stderr: String,
    pub millis: u64,
}

pub(crate) fn cap(mut text: String) -> String {
    if text.len() > MAX_OUTPUT {
        let mut end = MAX_OUTPUT;
        while !text.is_char_boundary(end) {
            end -= 1;
        }
        text.truncate(end);
        text.push_str("\n… (output cut)");
    }
    text
}

/// Connect to an SSH session, run `command`, disconnect.
#[tauri::command]
#[tracing::instrument(skip(app, state, command))]
pub async fn session_run_command(
    app: tauri::AppHandle,
    state: State<'_, AppState>,
    session_id: String,
    command: String,
) -> Result<RunOutcome, String> {
    let command = command.trim();
    if command.is_empty() {
        return Err("Type a command to run".into());
    }
    let started = std::time::Instant::now();
    let ssh = open_saved_headless(&app, &state, &session_id, None).await?;
    let (stdout, stderr, exit_code) = exec_on_connection_with_exit_code_timeout(&ssh.handle, command, IDLE)
        .await
        .map_err(|e| e.to_string())?;
    drop(ssh);
    Ok(RunOutcome {
        exit_code,
        stdout: cap(stdout),
        stderr: cap(stderr),
        millis: started.elapsed().as_millis() as u64,
    })
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn long_output_is_cut_on_a_character_boundary() {
        assert_eq!(cap("short".into()), "short");
        let long = "é".repeat(MAX_OUTPUT);
        let out = cap(long);
        assert!(out.ends_with("(output cut)"));
        assert!(out.len() <= MAX_OUTPUT + 20);
    }
}
