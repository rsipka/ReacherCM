//! Run one command on a logged-in SSH connection, without a terminal: the
//! web app's "Run a command" on tagged or selected sessions, as the app's
//! `session_run_command` (src-tauri/src/ipc/session_run_commands.rs) does.
//! Each stream is cut at the same size; nothing is kept.

use std::time::Duration;

use js_sys::Promise;
use russh::ChannelMsg;
use serde::Serialize;
use wasm_bindgen::prelude::*;
use wasm_bindgen_futures::future_to_promise;

use crate::{js_err, shared_handle, stop::guarded, timer::sleep, WebSsh};

/// Output kept per stream; the rest is cut, with a note (as the app).
const MAX_OUTPUT: usize = 64 * 1024;
/// A command that prints nothing for this long is given up on (as the app).
const IDLE: Duration = Duration::from_secs(120);

#[derive(Serialize, Debug, PartialEq)]
#[serde(rename_all = "camelCase")]
struct Outcome {
    /// The command's exit code; None when the server sent none (the
    /// connection closed early: it may or may not have run to the end).
    exit_code: Option<i64>,
    /// The signal that ended it, when one did (it ran).
    exit_signal: Option<String>,
    stdout: String,
    stderr: String,
}

/// Up to the limit, the rest counted as cut.
fn keep(out: &mut Vec<u8>, cut: &mut bool, data: &[u8]) {
    let room = MAX_OUTPUT.saturating_sub(out.len());
    if data.len() > room {
        *cut = true;
    }
    out.extend_from_slice(&data[..data.len().min(room)]);
}

fn text(bytes: &[u8], cut: bool) -> String {
    let mut s = String::from_utf8_lossy(bytes).into_owned();
    if cut {
        s.push_str("\n… (output cut)");
    }
    s
}

#[wasm_bindgen]
impl WebSsh {
    /// Run `command` and wait for it to end, as JSON `{exitCode, exitSignal,
    /// stdout, stderr}` (`exitCode` null when the server never said how it
    /// ended). `stop` ends it early (the person pressed Stop, or the
    /// dialog closed); two minutes without output also end it. An error
    /// starting `not_sent:` means the server never got the command; after
    /// any other one it may have run.
    pub fn exec(&self, command: String, stop: Option<Promise>) -> Promise {
        let state = self.clone_inner();
        future_to_promise(async move {
            let outcome = guarded(
                async {
                    let handle = shared_handle(&state)?;
                    // Refused before the command went out: the page may simply run it again.
                    let mut channel = handle.0.channel_open_session().await.map_err(|e| js_err(format!("not_sent: ssh: {e}")))?;
                    drop(handle);
                    channel.exec(true, command.as_str()).await.map_err(|e| js_err(format!("ssh: {e}")))?;
                    let (mut stdout, mut stderr) = (Vec::new(), Vec::new());
                    let (mut cut_out, mut cut_err) = (false, false);
                    let mut exit_code = None;
                    let mut exit_signal = None;
                    loop {
                        let message = tokio::select! {
                            biased;
                            m = channel.wait() => m,
                            _ = sleep(IDLE) => return Err(js_err("run_idle")),
                        };
                        match message {
                            Some(ChannelMsg::Data { data }) => keep(&mut stdout, &mut cut_out, &data),
                            Some(ChannelMsg::ExtendedData { data, .. }) => keep(&mut stderr, &mut cut_err, &data),
                            Some(ChannelMsg::ExitStatus { exit_status }) => exit_code = Some(i64::from(exit_status)),
                            Some(ChannelMsg::ExitSignal { signal_name, .. }) => exit_signal = Some(format!("{signal_name:?}")),
                            Some(ChannelMsg::Close) | None => break,
                            _ => {}
                        }
                    }
                    let _ = channel.close().await;
                    Ok(Outcome { exit_code, exit_signal, stdout: text(&stdout, cut_out), stderr: text(&stderr, cut_err) })
                },
                stop,
            )
            .await?;
            Ok(serde_json::to_string(&outcome).map_err(js_err)?.into())
        })
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn output_is_cut_at_the_limit_and_says_so() {
        let (mut out, mut cut) = (Vec::new(), false);
        keep(&mut out, &mut cut, &vec![b'a'; MAX_OUTPUT - 1]);
        assert!(!cut);
        keep(&mut out, &mut cut, b"bc");
        assert!(cut);
        assert_eq!(out.len(), MAX_OUTPUT);
        assert!(text(&out, cut).ends_with("(output cut)"));
        assert_eq!(text(b"ok", false), "ok");
    }
}
