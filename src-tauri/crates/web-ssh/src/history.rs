//! Command history for the web app's command picker, with the app's own
//! code (`src-tauri/src/history`): a server's shell history read over SSH
//! (Atuin, fish, zsh, bash; lines that look like secrets left out), and the
//! commands typed in a browser terminal, found the way the app's recorder
//! finds them (echo, prompts, shell integration marks; password prompts and
//! full-screen programs left out). Nothing here is stored.

#[path = "../../../src/history/scrub.rs"]
#[allow(dead_code)]
pub(crate) mod scrub;

#[path = "../../../src/history/capture.rs"]
#[allow(dead_code)]
pub(crate) mod capture;

#[path = "../../../src/history/server.rs"]
pub(crate) mod server;

use js_sys::Promise;
use russh::ChannelMsg;
use serde::Serialize;
use wasm_bindgen::prelude::*;
use wasm_bindgen_futures::future_to_promise;

use self::capture::{Capture, Event};
use self::scrub::Scrubber;
use crate::{js_err, shared_handle, stop::guarded, WebSsh};

/// More output than this from the history script is cut (a few thousand
/// commands are far less).
const MAX_OUTPUT: usize = 8 << 20;

fn json(value: &impl Serialize) -> Result<String, JsValue> {
    serde_json::to_string(value).map_err(js_err)
}

#[wasm_bindgen]
impl WebSsh {
    /// The server's own shell history, newest first and each command once,
    /// as JSON `[{text, source}]`. `patterns` are the user's secret patterns
    /// (Settings > Sessions > History); `stop` ends a slow read.
    #[wasm_bindgen(js_name = serverHistory)]
    pub fn server_history(&self, patterns: Vec<String>, stop: Option<Promise>) -> Promise {
        let state = self.clone_inner();
        future_to_promise(async move {
            let output = guarded(
                async {
                    let handle = shared_handle(&state)?;
                    let mut channel = handle.0.channel_open_session().await.map_err(|e| js_err(format!("ssh: {e}")))?;
                    drop(handle);
                    channel
                        .exec(true, server::script())
                        .await
                        .map_err(|e| js_err(format!("ssh: {e}")))?;
                    let mut out = Vec::new();
                    while let Some(message) = channel.wait().await {
                        match message {
                            ChannelMsg::Data { data } => {
                                let room = MAX_OUTPUT.saturating_sub(out.len());
                                out.extend_from_slice(&data[..data.len().min(room)]);
                                if room <= data.len() {
                                    break;
                                }
                            }
                            ChannelMsg::Eof | ChannelMsg::Close => break,
                            _ => {}
                        }
                    }
                    let _ = channel.close().await;
                    Ok(out)
                },
                stop,
            )
            .await?;
            let (scrubber, _) = Scrubber::new(Vec::new(), &patterns);
            let commands = server::parse(&String::from_utf8_lossy(&output), &scrubber);
            Ok(json(&commands)?.into())
        })
    }
}

/// A command found in a terminal's traffic.
#[derive(Serialize)]
#[serde(tag = "kind", rename_all = "camelCase")]
enum Found {
    Command { at: f64, text: String, cwd: Option<String>, redacted: bool, confirmed: bool },
    Exit { code: i64 },
}

fn found(events: Vec<Event>) -> Result<String, JsValue> {
    let list: Vec<Found> = events
        .into_iter()
        .filter_map(|event| match event {
            Event::Command { at, text, cwd, redacted, confirmed } => Some(Found::Command { at: at as f64, text, cwd, redacted, confirmed }),
            Event::Exit { code } => Some(Found::Exit { code }),
            Event::Output { .. } => None,
        })
        .collect();
    json(&list)
}

/// One terminal's commands, as the app's recorder finds them. Each call
/// returns what it found, as JSON `[{kind: "command", at, text, cwd,
/// redacted} | {kind: "exit", code}]`; times are milliseconds.
#[wasm_bindgen]
pub struct WebCommandCapture(Capture);

#[wasm_bindgen]
impl WebCommandCapture {
    /// `secrets`: what the session logs in with, masked if typed;
    /// `patterns`: the user's secret patterns.
    #[wasm_bindgen(constructor)]
    pub fn new(secrets: Vec<String>, patterns: Vec<String>, syncing: bool) -> Result<WebCommandCapture, JsError> {
        let (scrubber, bad) = Scrubber::new(secrets, &patterns);
        if !bad.is_empty() {
            return Err(JsError::new("invalid history patterns"));
        }
        let mut capture = Capture::new(scrubber);
        capture.check_shell_prompt = syncing;
        Ok(WebCommandCapture(capture))
    }

    /// Text the terminal printed.
    pub fn output(&mut self, now: f64, text: &str) -> Result<String, JsValue> {
        found(self.0.output(now as i64, text))
    }

    /// Bytes typed (or pasted) into the terminal.
    pub fn input(&mut self, now: f64, data: &[u8]) -> Result<String, JsValue> {
        found(self.0.input(now as i64, data))
    }

    /// Call now and then, so a command whose line never ended is let go.
    pub fn tick(&mut self, now: f64) -> Result<String, JsValue> {
        found(self.0.tick(now as i64))
    }

    /// The terminal closed.
    pub fn finish(&mut self, now: f64) -> Result<String, JsValue> {
        found(self.0.finish(now as i64))
    }
}
