//! Session history: what the terminal and the search panel call; see
//! [`crate::history`].

use crate::history::store::{Forget, Hit, Query, Retention, Stats};
use crate::history::{TapConfig, TapStatus};

/// Starts recording a terminal stream (a PTY id, a Telnet id, an SSH
/// connection id). Called before the stream's data flows.
#[tauri::command]
pub fn history_start(stream: String, config: TapConfig) -> Result<TapStatus, String> {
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
    crate::history::with_store(&app, async |s| s.forget(&what).await).await
}

#[tauri::command]
pub fn history_configure(retention: Retention) {
    crate::history::configure(retention);
}

/// This device's opt-in to terminal history sync through the account.
#[cfg(desktop)]
#[tauri::command]
pub fn history_sync_configure(enabled: bool) {
    crate::history::sync::set_enabled(enabled);
}

#[cfg(desktop)]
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
