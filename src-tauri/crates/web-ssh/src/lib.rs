//! SSH in the Reacher CM web app, through a Reacher Link agent.
//!
//! The browser opens a WebSocket to the Sync server's hub with a pass,
//! speaks TLS 1.3 inside it to the agent (pinned to the agent's key, so the
//! hub only sees ciphertext), and runs SSH (russh) over that. Everything
//! from the agent on is end to end between the browser and the server.
//!
//! The server's host key is only recorded during the handshake; nothing is
//! sent to the server (no user name, no password) until the page has checked
//! it and asks to log in.

mod agent;
mod ws;

use std::cell::RefCell;
use std::rc::Rc;
use std::sync::{Arc, Mutex};

use base64::Engine;
use js_sys::{Function, Promise, Uint8Array};
use russh::client::{self, AuthResult, Handle, KeyboardInteractiveAuthResponse};
use russh::keys::{HashAlg, PrivateKeyWithHashAlg};
use russh::{ChannelMsg, ChannelWriteHalf};
use wasm_bindgen::prelude::*;
use wasm_bindgen_futures::{future_to_promise, spawn_local};

use crate::ws::OneThread;

fn js_err(message: impl std::fmt::Display) -> JsValue {
    JsError::new(&message.to_string()).into()
}

#[derive(Clone)]
struct HostKey {
    algorithm: String,
    fingerprint: String,
}

struct Client {
    host_key: Arc<Mutex<Option<HostKey>>>,
}

impl client::Handler for Client {
    type Error = russh::Error;

    async fn check_server_key(&mut self, key: &russh::keys::PublicKeyOrCertificate) -> Result<bool, Self::Error> {
        let key = match key {
            russh::keys::PublicKeyOrCertificate::PublicKey { key, .. } => key.clone(),
            russh::keys::PublicKeyOrCertificate::Certificate(cert) => cert.public_key().clone().into(),
        };
        *self.host_key.lock().unwrap() = Some(HostKey {
            algorithm: key.algorithm().as_str().to_string(),
            fingerprint: key.fingerprint(HashAlg::Sha256).to_string(),
        });
        Ok(true)
    }
}

type Channel = ChannelWriteHalf<client::Msg>;

struct State {
    handle: Option<OneThread<Handle<Client>>>,
    channel: Option<Rc<OneThread<Channel>>>,
    host_key: Option<HostKey>,
}

/// One SSH connection through an agent.
#[wasm_bindgen]
pub struct WebSsh(Rc<RefCell<State>>);

fn take_handle(state: &Rc<RefCell<State>>) -> Result<OneThread<Handle<Client>>, JsValue> {
    state.borrow_mut().handle.take().ok_or_else(|| js_err("the connection is closed"))
}

#[wasm_bindgen]
impl WebSsh {
    /// Connect through the hub at `hubUrl` with `pass` to the agent holding
    /// `agentKey` (base64url Ed25519), and run the SSH handshake.
    /// Resolves to a `WebSsh`; check `hostKey()` before logging in.
    pub fn connect(hub_url: String, pass: String, agent_key: String) -> Promise {
        future_to_promise(async move {
            let key: [u8; 32] = base64::engine::general_purpose::URL_SAFE_NO_PAD
                .decode(agent_key.trim_end_matches('='))
                .ok()
                .and_then(|k| k.try_into().ok())
                .ok_or_else(|| js_err("invalid agent key"))?;
            let stream = agent::connect(&hub_url, &pass, &key).await.map_err(js_err)?;
            let host_key = Arc::new(Mutex::new(None));
            let config = Arc::new(client::Config {
                inactivity_timeout: None,
                keepalive_interval: None,
                ..Default::default()
            });
            let handle = client::connect_stream(config, stream, Client { host_key: host_key.clone() })
                .await
                .map_err(|e| js_err(format!("ssh: {e}")))?;
            let host_key = host_key.lock().unwrap().clone();
            let state = State { handle: Some(OneThread(handle)), channel: None, host_key };
            Ok(WebSsh(Rc::new(RefCell::new(state))).into())
        })
    }

    /// The server's host key: `{ algorithm, fingerprint }` (`SHA256:...`).
    #[wasm_bindgen(js_name = hostKey)]
    pub fn host_key(&self) -> JsValue {
        let state = self.0.borrow();
        let Some(key) = &state.host_key else { return JsValue::NULL };
        let out = js_sys::Object::new();
        let _ = js_sys::Reflect::set(&out, &"algorithm".into(), &key.algorithm.as_str().into());
        let _ = js_sys::Reflect::set(&out, &"fingerprint".into(), &key.fingerprint.as_str().into());
        out.into()
    }

    /// Log in with a password, falling back to keyboard-interactive (which
    /// many servers use for passwords). Resolves to true when accepted.
    #[wasm_bindgen(js_name = authPassword)]
    pub fn auth_password(&self, user: String, password: String) -> Promise {
        let state = self.0.clone();
        future_to_promise(async move {
            let mut handle = take_handle(&state)?;
            let result = async {
                if let AuthResult::Success = handle.0.authenticate_password(user.clone(), password.clone()).await? {
                    return Ok::<bool, russh::Error>(true);
                }
                let mut reply = handle.0.authenticate_keyboard_interactive_start(user, None::<String>).await?;
                for _ in 0..3 {
                    match reply {
                        KeyboardInteractiveAuthResponse::Success => return Ok(true),
                        KeyboardInteractiveAuthResponse::Failure { .. } => return Ok(false),
                        KeyboardInteractiveAuthResponse::InfoRequest { prompts, .. } => {
                            let answers = prompts.iter().map(|_| password.clone()).collect();
                            reply = handle.0.authenticate_keyboard_interactive_respond(answers).await?;
                        }
                    }
                }
                Ok(false)
            }
            .await;
            state.borrow_mut().handle = Some(handle);
            result.map(JsValue::from).map_err(|e| js_err(format!("ssh: {e}")))
        })
    }

    /// Log in with a private key (OpenSSH or PEM text). Resolves to true when accepted.
    #[wasm_bindgen(js_name = authKey)]
    pub fn auth_key(&self, user: String, key: String, passphrase: Option<String>) -> Promise {
        let state = self.0.clone();
        future_to_promise(async move {
            let private = russh::keys::decode_secret_key(&key, passphrase.as_deref().filter(|p| !p.is_empty()))
                .map_err(|_| js_err("key_unreadable"))?;
            let mut handle = take_handle(&state)?;
            let result = async {
                let hash = if private.algorithm().is_rsa() {
                    handle.0.best_supported_rsa_hash().await?.flatten()
                } else {
                    None
                };
                let key = PrivateKeyWithHashAlg::new(Arc::new(private), hash);
                Ok::<bool, russh::Error>(matches!(handle.0.authenticate_publickey(user, key).await?, AuthResult::Success))
            }
            .await;
            state.borrow_mut().handle = Some(handle);
            result.map(JsValue::from).map_err(|e| js_err(format!("ssh: {e}")))
        })
    }

    /// Open a shell with a terminal of `cols` x `rows`. `onData` gets each
    /// chunk of output (Uint8Array); `onClose` gets the exit status or null.
    #[wasm_bindgen(js_name = openShell)]
    pub fn open_shell(&self, term: String, cols: u32, rows: u32, on_data: Function, on_close: Function) -> Promise {
        let state = self.0.clone();
        future_to_promise(async move {
            let handle = take_handle(&state)?;
            let opened = handle.0.channel_open_session().await;
            state.borrow_mut().handle = Some(handle);
            let channel = opened.map_err(|e| js_err(format!("ssh: {e}")))?;
            channel
                .request_pty(false, &term, cols, rows, 0, 0, &[])
                .await
                .map_err(|e| js_err(format!("ssh: {e}")))?;
            channel.request_shell(false).await.map_err(|e| js_err(format!("ssh: {e}")))?;
            let (mut read, write) = channel.split();
            state.borrow_mut().channel = Some(Rc::new(OneThread(write)));
            let reader_state = state.clone();
            spawn_local(async move {
                let mut status = JsValue::NULL;
                while let Some(message) = read.wait().await {
                    match message {
                        ChannelMsg::Data { data } | ChannelMsg::ExtendedData { data, .. } => {
                            let _ = on_data.call1(&JsValue::NULL, &Uint8Array::from(&data[..]));
                        }
                        ChannelMsg::ExitStatus { exit_status } => status = exit_status.into(),
                        ChannelMsg::Close => break,
                        _ => {}
                    }
                }
                reader_state.borrow_mut().channel = None;
                let _ = on_close.call1(&JsValue::NULL, &status);
            });
            Ok(JsValue::UNDEFINED)
        })
    }

    /// Send keystrokes or pasted text to the shell.
    pub fn write(&self, data: Vec<u8>) -> Promise {
        let channel = self.0.borrow().channel.clone();
        future_to_promise(async move {
            let channel = channel.ok_or_else(|| js_err("the shell is closed"))?;
            channel.0.data(&data[..]).await.map_err(|e| js_err(format!("ssh: {e}")))?;
            Ok(JsValue::UNDEFINED)
        })
    }

    /// Tell the server the terminal's new size.
    pub fn resize(&self, cols: u32, rows: u32) -> Promise {
        let channel = self.0.borrow().channel.clone();
        future_to_promise(async move {
            if let Some(channel) = channel {
                let _ = channel.0.window_change(cols, rows, 0, 0).await;
            }
            Ok(JsValue::UNDEFINED)
        })
    }

    /// End the connection.
    pub fn close(&self) -> Promise {
        let state = self.0.clone();
        future_to_promise(async move {
            let handle = state.borrow_mut().handle.take();
            state.borrow_mut().channel = None;
            if let Some(handle) = handle {
                let _ = handle.0.disconnect(russh::Disconnect::ByApplication, "", "en").await;
            }
            Ok(JsValue::UNDEFINED)
        })
    }
}
