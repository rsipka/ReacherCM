//! Telnet in the web app, with the same protocol code as the app
//! (`src-tauri/src/telnet/protocol.rs`): option negotiation, window size,
//! Enter/Backspace choices, raw TCP mode, and the saved login typed in at
//! the device's prompts during the first minute.

#[path = "../../../src/telnet/protocol.rs"]
#[allow(dead_code)]
mod protocol;

use std::cell::RefCell;
use std::rc::Rc;

use futures::lock::Mutex as AsyncMutex;
use js_sys::{Function, Promise, Uint8Array};
use tokio::io::{AsyncReadExt, AsyncWriteExt, WriteHalf};
use wasm_bindgen::prelude::*;
use wasm_bindgen_futures::{future_to_promise, spawn_local};

use self::protocol::{AutoLogin, LoginStep, TelnetCodec, TelnetOptions};
use crate::js_err;
use crate::tcp::{BoxIo, Keep, WebTcp};

/// How long after connecting a login prompt is answered.
const LOGIN_WINDOW_MS: f64 = 60_000.0;

type Writer = Rc<AsyncMutex<Option<WriteHalf<BoxIo>>>>;

/// A Telnet (or raw TCP) terminal.
#[wasm_bindgen]
pub struct WebTelnet {
    codec: Rc<RefCell<TelnetCodec>>,
    writer: Writer,
    _keep: Keep,
}

async fn send(writer: &Writer, bytes: &[u8]) -> Result<(), JsValue> {
    if bytes.is_empty() {
        return Ok(());
    }
    let mut guard = writer.lock().await;
    let Some(w) = guard.as_mut() else { return Err(js_err("the connection is closed")) };
    w.write_all(bytes).await.map_err(js_err)?;
    w.flush().await.map_err(js_err)
}

#[wasm_bindgen]
impl WebTelnet {
    /// Start Telnet over `tcp` (which is used up). `options` is the session's
    /// saved `telnet` settings as JSON (or empty); `username`/`password` are
    /// typed in at the device's prompts. `onData` gets terminal output
    /// (Uint8Array), `onClose` an error message or null.
    #[allow(clippy::too_many_arguments)]
    pub fn start(
        tcp: WebTcp,
        options: String,
        cols: u16,
        rows: u16,
        username: Option<String>,
        password: Option<String>,
        on_data: Function,
        on_close: Function,
    ) -> Result<WebTelnet, JsValue> {
        let mut tcp = tcp;
        let io = tcp.io.take().ok_or_else(|| js_err("the connection is closed"))?;
        let mut options: TelnetOptions = if options.trim().is_empty() {
            TelnetOptions::default()
        } else {
            serde_json::from_str(&options).map_err(|e| js_err(format!("telnet settings: {e}")))?
        };
        // The Proxmox console framing is only for a Proxmox console's own
        // stream, never from a session's saved settings.
        if tcp.proxmox_console {
            options.mode = protocol::TelnetMode::Proxmox;
        } else if options.mode == protocol::TelnetMode::Proxmox {
            options.mode = protocol::TelnetMode::Active;
        }
        let codec = Rc::new(RefCell::new(TelnetCodec::new(options, cols, rows)));
        let (mut reader, writer) = tokio::io::split(io);
        let writer: Writer = Rc::new(AsyncMutex::new(Some(writer)));

        let start = codec.borrow_mut().start();
        let task_codec = codec.clone();
        let task_writer = writer.clone();
        spawn_local(async move {
            let mut error: Option<String> = None;
            if let Err(e) = send(&task_writer, &start).await {
                error = Some(js_message(&e));
            }
            let mut login = AutoLogin::new(username, password);
            let login_until = js_sys::Date::now() + LOGIN_WINDOW_MS;
            let mut buf = vec![0u8; 16 << 10];
            while error.is_none() {
                let n = match reader.read(&mut buf).await {
                    Ok(0) => break,
                    Ok(n) => n,
                    // A Link agent ends the TLS without close_notify when the
                    // device hangs up: that is an ordinary end.
                    Err(e) if e.kind() == std::io::ErrorKind::UnexpectedEof => break,
                    Err(e) => {
                        error = Some(e.to_string());
                        break;
                    }
                };
                let received = task_codec.borrow_mut().receive(&buf[..n]);
                let mut reply = received.reply;
                if login.active() {
                    if js_sys::Date::now() > login_until {
                        login.stop();
                    } else if let Some(step) = login.feed(&received.data) {
                        let mut typed = match step {
                            LoginStep::Username(u) => u.into_bytes(),
                            LoginStep::Password(p) => p.into_bytes(),
                        };
                        typed.push(b'\r');
                        reply.extend_from_slice(&task_codec.borrow().encode(&typed));
                    }
                }
                if let Err(e) = send(&task_writer, &reply).await {
                    error = Some(js_message(&e));
                    break;
                }
                if !received.data.is_empty() {
                    let _ = on_data.call1(&JsValue::NULL, &Uint8Array::from(&received.data[..]));
                }
            }
            // Closed from the page: whatever the read saw is no error.
            let closed_here = task_writer.lock().await.take().is_none();
            let reason = error.filter(|_| !closed_here).map(JsValue::from).unwrap_or(JsValue::NULL);
            let _ = on_close.call1(&JsValue::NULL, &reason);
        });
        Ok(WebTelnet { codec, writer, _keep: tcp.keep.take() })
    }

    /// Send what the user typed.
    pub fn write(&self, data: Vec<u8>) -> Promise {
        let bytes = self.codec.borrow().encode(&data);
        let writer = self.writer.clone();
        future_to_promise(async move {
            send(&writer, &bytes).await?;
            Ok(JsValue::UNDEFINED)
        })
    }

    /// Tell the device the terminal's new size (when it asked for NAWS).
    pub fn resize(&self, cols: u16, rows: u16) -> Promise {
        let bytes = self.codec.borrow_mut().resize(cols, rows);
        let writer = self.writer.clone();
        future_to_promise(async move {
            let _ = send(&writer, &bytes).await;
            Ok(JsValue::UNDEFINED)
        })
    }

    /// End the connection.
    pub fn close(&self) -> Promise {
        let writer = self.writer.clone();
        future_to_promise(async move {
            if let Some(mut w) = writer.lock().await.take() {
                let _ = w.shutdown().await;
            }
            Ok(JsValue::UNDEFINED)
        })
    }
}

fn js_message(e: &JsValue) -> String {
    e.as_string()
        .or_else(|| e.dyn_ref::<js_sys::Error>().map(|e| String::from(e.message())))
        .unwrap_or_else(|| "write failed".into())
}

#[cfg(test)]
mod tests {
    use super::protocol::{TelnetMode, TelnetOptions};

    #[test]
    fn saved_settings_parse() {
        let options: TelnetOptions = serde_json::from_str(r#"{"mode":"raw","newline":"cr"}"#).unwrap();
        assert_eq!(options.mode, TelnetMode::Raw);
    }
}
