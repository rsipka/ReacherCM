//! Files for the session log viewer. The webview never names a path to
//! read: it gets either the log a terminal is writing right now (by its
//! stream) or a file the person picked in the system's Open dialog, so a
//! page in the webview cannot use this to read anything else.

use base64::{engine::general_purpose::STANDARD as BASE64, Engine};
use serde::Serialize;

/// The largest log the viewer opens. Replaying is done in the webview and
/// keeps everything in memory.
const MAX_LOG_BYTES: u64 = 64 * 1024 * 1024;

#[derive(Debug, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct OpenedLog {
    /// The file's name, for the title.
    pub name: String,
    /// Where it is, shown in the viewer; a `content://` link on Android.
    pub path: String,
    /// The bytes, base64.
    pub data: String,
}

fn too_big(len: u64) -> Result<(), String> {
    if len > MAX_LOG_BYTES {
        return Err(format!("the log is {} MB; the viewer opens up to {} MB", len / (1024 * 1024), MAX_LOG_BYTES / (1024 * 1024)));
    }
    Ok(())
}

/// Opens a log for the viewer: the one `stream` is writing when given,
/// otherwise a file picked in the Open dialog (starting in `folder`, the
/// logging folder from Settings, or the default one). `None` when the
/// dialog was cancelled.
#[tauri::command]
pub async fn session_log_open(app: tauri::AppHandle, stream: Option<String>, folder: Option<String>) -> Result<Option<OpenedLog>, String> {
    if let Some(stream) = stream {
        let path = crate::ssh::session_log::log_path(&stream).ok_or("this tab is not writing a log any more")?;
        too_big(tokio::fs::metadata(&path).await.map_err(|e| e.to_string())?.len())?;
        let bytes = tokio::fs::read(&path).await.map_err(|e| e.to_string())?;
        let name = path.file_name().map(|n| n.to_string_lossy().into_owned()).unwrap_or_default();
        return Ok(Some(OpenedLog { name, path: path.display().to_string(), data: BASE64.encode(bytes) }));
    }

    use tauri_plugin_dialog::DialogExt;
    let start = folder
        .map(|f| f.trim().to_string())
        .filter(|f| !f.is_empty())
        .map(std::path::PathBuf::from)
        .unwrap_or_else(crate::ssh::session_log::default_dir);
    let (tx, rx) = tokio::sync::oneshot::channel();
    let mut dialog = app.dialog().file();
    if start.is_dir() {
        dialog = dialog.set_directory(&start);
    }
    #[cfg(not(mobile))]
    {
        dialog = dialog.add_filter("Logs", &["log", "txt"]);
    }
    dialog.pick_file(move |picked| {
        let _ = tx.send(picked);
    });
    let Some(file) = rx.await.map_err(|e| e.to_string())? else {
        return Ok(None);
    };
    let path = match file.clone().into_path() {
        Ok(p) => p.to_string_lossy().into_owned(),
        Err(_) => file.to_string(),
    };
    if let Ok(meta) = tokio::fs::metadata(&path).await {
        too_big(meta.len())?;
    }
    let (name, bytes) = crate::ipc::vault_commands::picked_file::read_named(&app, &path).await?;
    too_big(bytes.len() as u64)?;
    Ok(Some(OpenedLog { name, path, data: BASE64.encode(bytes) }))
}

/// Saves what the viewer shows as plain text, where the person picks in
/// the Save dialog. False when it was cancelled.
#[tauri::command]
pub async fn session_log_export(app: tauri::AppHandle, name: String, text: String) -> Result<bool, String> {
    use tauri_plugin_dialog::DialogExt;
    let (tx, rx) = tokio::sync::oneshot::channel();
    app.dialog().file().set_file_name(name).save_file(move |picked| {
        let _ = tx.send(picked);
    });
    let Some(file) = rx.await.map_err(|e| e.to_string())? else {
        return Ok(false);
    };
    let path = match file.clone().into_path() {
        Ok(p) => p.to_string_lossy().into_owned(),
        Err(_) => file.to_string(),
    };
    crate::ipc::vault_commands::picked_file::write(&app, &path, text.as_bytes()).await?;
    Ok(true)
}
