//! Session history: what the terminal and the search panel call; see
//! [`crate::history`].

use crate::history::store::{Forget, Hit, Query, Retention, Stats};
use crate::history::{TapConfig, TapStatus};

/// Starts recording a terminal stream (a PTY id, a Telnet id, an SSH
/// connection id). Called before the stream's data flows.
#[tauri::command]
pub fn history_start(stream: String, mut config: TapConfig) -> Result<TapStatus, String> {
    // The secrets to mask come as handles when they are saved ones (see
    // `secret_handles`); one that cannot be opened is left out.
    config.secrets.retain_mut(|s| crate::secret_handles::resolve(s).is_ok());
    crate::history::start(&stream, config)
}

/// Validate with the same regex engine used by the recorder.
#[tauri::command]
pub fn history_check_mask_pattern(
    pattern: String,
    before: String,
    selection: String,
    after: String,
) -> Result<bool, String> {
    if pattern.is_empty() || pattern.len() > 16_384 || pattern.contains(['\r', '\n']) {
        return Err("Invalid masking pattern".into());
    }
    let regex = regex::Regex::new(&pattern).map_err(|_| "Invalid masking pattern".to_string())?;
    let start = before.len();
    let end = start + selection.len();
    let line = before + &selection + &after;
    let covers_selection = regex.find_iter(&line).any(|matched| matched.start() <= start && matched.end() >= end);
    Ok(covers_selection)
}

#[tauri::command]
pub fn history_stop(stream: String) {
    crate::history::stop(&stream);
}

#[tauri::command]
pub fn history_pause(stream: String, paused: bool) -> Option<TapStatus> {
    crate::history::pause(&stream, paused)
}

#[tauri::command]
pub fn history_status(stream: String) -> Option<TapStatus> {
    crate::history::status(&stream)
}

#[tauri::command]
pub async fn history_search(app: tauri::AppHandle, query: Query) -> Result<Vec<Hit>, String> {
    crate::history::with_store(&app, async |s| s.search(&query).await).await
}

#[tauri::command]
pub async fn history_transcript(app: tauri::AppHandle, run: String) -> Result<Vec<Hit>, String> {
    crate::history::with_store(&app, async |s| s.transcript(&run).await).await
}

#[tauri::command]
pub async fn history_forget(app: tauri::AppHandle, what: Forget) -> Result<(), String> {
    crate::history::with_store(&app, async |s| s.forget(&what).await).await?;
    if !matches!(what, Forget::Output { .. }) {
        crate::history::sync::request_upload();
    }
    Ok(())
}

#[tauri::command]
pub fn history_configure(retention: Retention) {
    crate::history::configure(retention);
}

/// This device's opt-in to terminal history sync through the account.
#[tauri::command]
pub fn history_sync_configure(enabled: bool) {
    crate::history::sync::set_enabled(enabled);
}

#[tauri::command]
pub fn history_sync_status() -> crate::history::sync::Status {
    crate::history::sync::current_status()
}

#[tauri::command]
pub async fn history_stats(app: tauri::AppHandle) -> Result<Stats, String> {
    crate::history::with_store(&app, async |s| s.stats().await).await
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn mask_pattern_must_cover_the_selection_in_context() {
        let check = |pattern: &str| history_check_mask_pattern(
            pattern.into(), "EXAMPLE_FIELD='".into(), "café example".into(), "'".into(),
        );
        assert_eq!(check(r"^EXAMPLE_FIELD=.+"), Ok(true));
        assert_eq!(check(r"café example"), Ok(true));
        assert_eq!(check(r"café"), Ok(false));
        assert_eq!(check(r"EXAMPLE_FIELD"), Ok(false));
        // Rust regex rejects constructs that the terminal recorders cannot use.
        assert!(check(r"(?<=EXAMPLE_FIELD=).+").is_err());
    }
}

/// The shell history on the server of an open SSH connection, for the
/// command picker: newest first, each once, secrets left out. Read fresh
/// each time and never stored ([`crate::history::server`]). Empty when the
/// server has none the app can read (a router, Windows).
#[tauri::command]
pub async fn history_server_commands(
    state: tauri::State<'_, crate::state::AppState>,
    connection_id: String,
    patterns: Vec<String>,
) -> Result<Vec<crate::history::server::ServerCommand>, String> {
    let handle = {
        let manager = state.ssh_manager.lock().await;
        manager.get_handle(&connection_id).map_err(|e| e.to_string())?
    };
    let (out, _, _) = crate::ssh::client::exec_on_connection_with_exit_code_timeout(
        &handle,
        &crate::history::server::script(),
        std::time::Duration::from_secs(8),
    )
    .await
    .map_err(|e| e.to_string())?;
    let (scrubber, _) = crate::history::scrub::Scrubber::new(Vec::new(), &patterns);
    Ok(crate::history::server::parse(&out, &scrubber))
}

/// Where this computer's Atuin history is, and how many commands it has;
/// no path when Atuin is not set up here ([`crate::history::atuin`]).
#[tauri::command]
pub async fn history_atuin_status() -> crate::history::atuin::Status {
    crate::history::atuin::status().await
}

/// Searches this computer's Atuin history, read-only. Secrets are masked;
/// for the picker (`unique`) such commands are left out instead.
#[tauri::command]
pub async fn history_atuin_search(
    query: crate::history::atuin::Query,
    patterns: Vec<String>,
) -> Result<Vec<crate::history::atuin::Hit>, String> {
    let (scrubber, _) = crate::history::scrub::Scrubber::new(Vec::new(), &patterns);
    let drop_secrets = query.unique;
    crate::history::atuin::search(&query, &scrubber, drop_secrets).await
}
