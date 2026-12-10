//! X programs started from an SSH tab without a shell: "Run X
//! application…". Each runs on a channel of its own on the tab's
//! connection, with X11 asked for on that channel (the same fake cookie as
//! the tab's, so its windows come through the same forwarding) and a
//! terminal, so closing the channel hangs it up as closing a terminal
//! would. What it prints is kept (the last few KB) to say why it ended.

use std::collections::HashMap;
use std::sync::{Mutex, OnceLock};

use russh::ChannelMsg;
use serde::Serialize;
use tauri::Emitter;

use super::client::SharedHandle;
use super::x11::X11Auth;

/// How much of a program's output is kept.
const KEEP: usize = 4096;
/// How long the server has to answer the X11 and exec requests.
const ANSWER: std::time::Duration = std::time::Duration::from_secs(15);

/// One program, as the dialog lists it.
#[derive(Debug, Clone, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct XApp {
    pub id: u64,
    pub command: String,
    /// Unix time, ms.
    pub started: u64,
    pub running: bool,
    /// Its exit status, once it ended with one.
    pub exit_code: Option<u32>,
    /// The end of what it printed.
    pub output: String,
}

struct Entry {
    app: XApp,
    stop: Option<tokio::sync::oneshot::Sender<()>>,
}

fn table() -> &'static Mutex<HashMap<String, Vec<Entry>>> {
    static T: OnceLock<Mutex<HashMap<String, Vec<Entry>>>> = OnceLock::new();
    T.get_or_init(Default::default)
}

fn now_ms() -> u64 {
    std::time::SystemTime::now().duration_since(std::time::UNIX_EPOCH).map(|d| d.as_millis() as u64).unwrap_or(0)
}

/// Keeps the last `KEEP` bytes, on a character boundary.
fn keep_tail(out: &mut String) {
    if out.len() > KEEP {
        let mut cut = out.len() - KEEP;
        while !out.is_char_boundary(cut) {
            cut += 1;
        }
        out.drain(..cut);
    }
}

/// Terminal output, as plain text: no colour codes or carriage returns.
pub fn plain(text: &str) -> String {
    let mut out = String::with_capacity(text.len());
    let mut chars = text.chars().peekable();
    while let Some(c) = chars.next() {
        match c {
            '\x1b' => {
                // CSI: ESC [ … final byte in @..~; other escapes: one more char.
                if chars.peek() == Some(&'[') {
                    chars.next();
                    for n in chars.by_ref() {
                        if ('@'..='~').contains(&n) {
                            break;
                        }
                    }
                } else {
                    chars.next();
                }
            }
            '\r' => {}
            c if c.is_control() && c != '\n' && c != '\t' => {}
            c => out.push(c),
        }
    }
    out
}

/// Whether a command is acceptable: one line, not empty, not huge.
pub fn check_command(command: &str) -> Result<String, String> {
    let c = command.trim();
    if c.is_empty() {
        return Err("Type the program to run".into());
    }
    if c.contains('\n') || c.contains('\r') || c.contains('\0') {
        return Err("The command must be one line".into());
    }
    if c.len() > 4096 {
        return Err("The command is too long".into());
    }
    Ok(c.to_string())
}

/// The programs started on a connection, newest first.
pub fn list(connection_id: &str) -> Vec<XApp> {
    let t = table().lock().unwrap();
    let mut v: Vec<XApp> = t.get(connection_id).map(|e| e.iter().map(|e| e.app.clone()).collect()).unwrap_or_default();
    v.reverse();
    v
}

/// Ends a program: its channel is closed, which hangs up its terminal.
pub fn stop(connection_id: &str, id: u64) -> bool {
    let mut t = table().lock().unwrap();
    let Some(e) = t.get_mut(connection_id).and_then(|v| v.iter_mut().find(|e| e.app.id == id)) else { return false };
    e.stop.take().map(|s| s.send(()).is_ok()).unwrap_or(false)
}

/// Removes the programs that have ended from the list.
pub fn clear_ended(connection_id: &str) {
    let mut t = table().lock().unwrap();
    if let Some(v) = t.get_mut(connection_id) {
        v.retain(|e| e.app.running);
    }
}

/// Forgets a connection's programs (it closed; their channels went with it).
pub fn forget(connection_id: &str) {
    table().lock().unwrap().remove(connection_id);
}

fn update(connection_id: &str, id: u64, f: impl FnOnce(&mut XApp)) {
    let mut t = table().lock().unwrap();
    if let Some(e) = t.get_mut(connection_id).and_then(|v| v.iter_mut().find(|e| e.app.id == id)) {
        f(&mut e.app);
    }
}

/// Waits for the answer to the one request on `channel` that asked for
/// one, keeping anything printed meanwhile.
async fn answer(channel: &mut russh::Channel<russh::client::Msg>, out: &mut String) -> Result<bool, String> {
    loop {
        match tokio::time::timeout(ANSWER, channel.wait()).await {
            Ok(Some(ChannelMsg::Success)) => return Ok(true),
            Ok(Some(ChannelMsg::Failure)) => return Ok(false),
            Ok(Some(ChannelMsg::Data { data })) | Ok(Some(ChannelMsg::ExtendedData { data, .. })) => out.push_str(&String::from_utf8_lossy(&data)),
            Ok(Some(_)) => {}
            Ok(None) => return Err("The server closed the channel".into()),
            Err(_) => return Err("The server did not answer".into()),
        }
    }
}

/// Starts `command` with X11 forwarding on a new channel of `handle`.
/// Returns once the server has accepted it; the program then runs on, and
/// `app_handle` gets `ssh-x11-apps-{connection_id}` when it ends.
pub async fn run(handle: &SharedHandle, auth: &X11Auth, connection_id: &str, command: &str, app_handle: Option<tauri::AppHandle>) -> Result<XApp, String> {
    static NEXT: std::sync::atomic::AtomicU64 = std::sync::atomic::AtomicU64::new(1);
    let command = check_command(command)?;
    let mut channel = {
        let h = handle.lock().await;
        h.channel_open_session().await.map_err(|e| format!("Cannot open a channel: {e}"))?
    };
    let mut out = String::new();
    channel.request_x11(true, false, auth.proto.as_str(), auth.fake_hex(), auth.screen).await.map_err(|e| e.to_string())?;
    if !answer(&mut channel, &mut out).await? {
        return Err("The server refused X11 forwarding for the program".into());
    }
    // A terminal: closing the channel then hangs the program up.
    channel.request_pty(false, "dumb", 120, 40, 0, 0, &[]).await.map_err(|e| e.to_string())?;
    channel.exec(true, command.as_bytes()).await.map_err(|e| e.to_string())?;
    if !answer(&mut channel, &mut out).await? {
        return Err("The server refused to run the command".into());
    }
    let id = NEXT.fetch_add(1, std::sync::atomic::Ordering::Relaxed);
    let app = XApp { id, command, started: now_ms(), running: true, exit_code: None, output: plain(&out) };
    let (stop_tx, mut stop_rx) = tokio::sync::oneshot::channel::<()>();
    table().lock().unwrap().entry(connection_id.to_string()).or_default().push(Entry { app: app.clone(), stop: Some(stop_tx) });

    let conn = connection_id.to_string();
    tokio::spawn(async move {
        let mut raw = out;
        let mut exit = None;
        let mut flush_at = tokio::time::Instant::now();
        loop {
            tokio::select! {
                _ = &mut stop_rx => {
                    let _ = channel.close().await;
                    break;
                }
                msg = channel.wait() => match msg {
                    Some(ChannelMsg::Data { data }) | Some(ChannelMsg::ExtendedData { data, .. }) => {
                        raw.push_str(&String::from_utf8_lossy(&data));
                        keep_tail(&mut raw);
                        // Not on every chunk: a chatty program would hold the lock.
                        if tokio::time::Instant::now() >= flush_at {
                            let text = plain(&raw);
                            update(&conn, id, |a| a.output = text);
                            flush_at = tokio::time::Instant::now() + std::time::Duration::from_millis(500);
                        }
                    }
                    Some(ChannelMsg::ExitStatus { exit_status }) => exit = Some(exit_status),
                    Some(_) => {}
                    None => break,
                }
            }
        }
        let text = plain(&raw);
        update(&conn, id, |a| {
            a.running = false;
            a.exit_code = exit;
            a.output = text;
        });
        if let Some(h) = app_handle {
            let _ = h.emit(&format!("ssh-x11-apps-{conn}"), ());
        }
    });
    Ok(app)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn plain_text_from_a_terminal() {
        assert_eq!(plain("\x1b[1;31merror\x1b[0m: no\r\n"), "error: no\n");
        assert_eq!(plain("a\x1b]0;title\x07b"), "a0;titleb");
        assert_eq!(plain("tab\tok\x08"), "tab\tok");
    }

    #[test]
    fn keeps_only_the_tail() {
        let mut s = "é".repeat(KEEP);
        keep_tail(&mut s);
        assert!(s.len() <= KEEP && s.chars().all(|c| c == 'é'));
    }

    #[test]
    fn commands() {
        assert_eq!(check_command("  xclock -digital "), Ok("xclock -digital".into()));
        assert!(check_command("").is_err());
        assert!(check_command("xterm\nrm -rf ~").is_err());
    }

    #[test]
    fn list_stop_and_clear() {
        let (tx, rx) = tokio::sync::oneshot::channel();
        let app = XApp { id: 900, command: "xclock".into(), started: 0, running: true, exit_code: None, output: String::new() };
        table().lock().unwrap().entry("test-conn".into()).or_default().push(Entry { app, stop: Some(tx) });
        assert_eq!(list("test-conn").len(), 1);
        assert!(stop("test-conn", 900));
        drop(rx);
        update("test-conn", 900, |a| a.running = false);
        clear_ended("test-conn");
        assert!(list("test-conn").is_empty());
        forget("test-conn");
    }
}
