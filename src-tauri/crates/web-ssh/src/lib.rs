//! SSH in the Reacher CM web app, through a Reacher Link agent.
//!
//! The browser opens a WebSocket to the Sync server's hub with a pass,
//! speaks TLS 1.3 inside it to the agent (pinned to the agent's key, so the
//! hub only sees ciphertext), and runs SSH (russh) over that. Everything
//! from the agent on is end to end between the browser and the server.
//!
//! A connection can also run through another one (`WebSsh.through`, like
//! `ssh -J`) or over a byte connection (`WebSsh.over`), which may have gone
//! through SOCKS or HTTP proxies first (`WebTcp.proxy`): so a route of a
//! Link agent, proxies and SSH jump hosts works too. Raw byte connections
//! (`WebTcp`) carry Telnet (`WebTelnet`) and remote desktops; `openSftp`
//! gives a file browser (`WebSftp`). HTTPS sessions (`WebProxmox`,
//! `WebBmc`) run the app's own code over HTTPS on such connections.
//!
//! The server's host key is only recorded during the handshake; nothing is
//! sent to the server (no user name, no password) until the page has checked
//! it and asks to log in.

mod agent;
mod cert;
mod proxy;
mod sftp;
mod stop;
mod tcp;
mod telnet;
mod rdp;
mod vnc;
mod ws;
mod history;
mod exec;

mod https;
mod socket;
mod timer;
mod keys;

/// Proxmox sessions (and the Proxmox console framing Telnet shares).
mod proxmox;
/// Server management (Redfish) sessions.
mod bmc;
/// S3 sessions (the file browser).
mod s3;
/// MQTT sessions (the broker explorer).
mod mqtt;
/// Kubernetes clusters.
mod k8s;

/// Certificate checks, as the app makes them for HTTPS sessions.
#[path = "../../../src/ftp/tls.rs"]
#[allow(dead_code)]
mod ftp_tls;
mod ftp {
    pub(crate) use super::ftp_tls as tls;
}

mod tls {
    #[allow(deprecated)]
    pub fn ring_provider() -> rustls::crypto::CryptoProvider {
        rustls::crypto::ring::default_provider()
    }
}

pub use bmc::WebBmc;
pub use proxmox::WebProxmox;
pub use k8s::{WebK8s, WebK8sLog};
pub use mqtt::WebMqtt;
pub use s3::WebS3;
pub use sftp::WebSftp;
pub use tcp::WebTcp;
pub use telnet::WebTelnet;

use std::cell::RefCell;
use std::rc::Rc;
use std::sync::{Arc, Mutex};

use js_sys::{Function, Promise, Uint8Array};
use russh::client::{self, AuthResult, Handle, KeyboardInteractiveAuthResponse};
use russh::keys::{HashAlg, PrivateKeyWithHashAlg};
use russh::{ChannelMsg, ChannelWriteHalf};
use wasm_bindgen::prelude::*;
use wasm_bindgen_futures::{future_to_promise, spawn_local};

use crate::tcp::{BoxIo, Keep};
use crate::ws::OneThread;

pub(crate) fn js_err(message: impl std::fmt::Display) -> JsValue {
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

pub(crate) struct State {
    /// Shared once logged in: a shell, SFTP and hops to further hosts can
    /// open channels side by side. Logging in needs it alone.
    handle: Option<Rc<OneThread<Handle<Client>>>>,
    channel: Option<Rc<OneThread<Channel>>>,
    host_key: Option<HostKey>,
    /// What this connection runs through (the previous SSH hop).
    _keep: Keep,
}

pub(crate) type Shared = Rc<RefCell<State>>;

/// One SSH connection through an agent (and maybe through other SSH hosts).
#[wasm_bindgen]
pub struct WebSsh(Shared);

impl WebSsh {
    pub(crate) fn clone_inner(&self) -> Shared {
        self.0.clone()
    }
}

fn closed() -> JsValue {
    js_err("the connection is closed")
}

/// The handle to use for opening a channel.
pub(crate) fn shared_handle(state: &Shared) -> Result<Rc<OneThread<Handle<Client>>>, JsValue> {
    state.borrow().handle.clone().ok_or_else(closed)
}

/// The handle alone, to log in with; put it back with `state.handle = Some(..)`.
fn take_handle(state: &Shared) -> Result<Rc<OneThread<Handle<Client>>>, JsValue> {
    let handle = state.borrow_mut().handle.take().ok_or_else(closed)?;
    if Rc::strong_count(&handle) > 1 {
        state.borrow_mut().handle = Some(handle);
        return Err(js_err("the connection is busy"));
    }
    Ok(handle)
}

fn ssh_err(e: impl std::fmt::Display) -> JsValue {
    js_err(format!("ssh: {e}"))
}

/// A direct-tcpip channel to `host:port` from the SSH server, as a stream.
pub(crate) async fn open_direct(state: &Shared, host: &str, port: u16) -> Result<OneThread<russh::ChannelStream<client::Msg>>, JsValue> {
    let handle = shared_handle(state)?;
    let channel = handle
        .0
        .channel_open_direct_tcpip(host.to_string(), u32::from(port), "127.0.0.1", 0)
        .await
        .map_err(|e| js_err(format!("ssh: {host}:{port} could not be reached through the jump host ({e})")))?;
    Ok(OneThread(channel.into_stream()))
}

/// The SSH handshake over `stream`; the host key is recorded, not judged.
async fn handshake(stream: BoxIo, keep: Keep) -> Result<WebSsh, JsValue> {
    let host_key = Arc::new(Mutex::new(None));
    let config = Arc::new(client::Config {
        inactivity_timeout: None,
        keepalive_interval: None,
        ..Default::default()
    });
    let handle = client::connect_stream(config, stream, Client { host_key: host_key.clone() })
        .await
        .map_err(ssh_err)?;
    let host_key = host_key.lock().unwrap().clone();
    let state = State { handle: Some(Rc::new(OneThread(handle))), channel: None, host_key, _keep: keep };
    Ok(WebSsh(Rc::new(RefCell::new(state))))
}

#[wasm_bindgen]
impl WebSsh {
    /// Connect through the hub at `hubUrl` with `pass` to the agent holding
    /// `agentKey` (base64url Ed25519), and run the SSH handshake.
    /// Resolves to a `WebSsh`; check `hostKey()` before logging in.
    pub fn connect(hub_url: String, pass: String, agent_key: String) -> Promise {
        future_to_promise(async move {
            let key = tcp::agent_key(&agent_key)?;
            let stream = agent::connect(&hub_url, &pass, &key).await.map_err(js_err)?;
            Ok(handshake(Box::new(stream), None).await?.into())
        })
    }

    /// Connect to the SSH server at `host:port` through this (logged in)
    /// one, like `ssh -J`. Resolves to a new `WebSsh`; check its `hostKey()`.
    /// The hop stays open while the new connection is in use.
    pub fn through(&self, host: String, port: u16) -> Promise {
        let via = self.0.clone();
        future_to_promise(async move {
            let stream = open_direct(&via, &host, port).await?;
            let keep: Rc<dyn std::any::Any> = via;
            Ok(handshake(Box::new(stream), Some(keep)).await?.into())
        })
    }

    /// SSH over `tcp` (used up), a byte connection to the server made some
    /// other way (through proxies, say). Resolves to a new `WebSsh`; check
    /// its `hostKey()`. `stop` ends the handshake (see `stop.rs`).
    pub fn over(tcp: WebTcp, stop: Option<Promise>) -> Promise {
        let mut tcp = tcp;
        let io = tcp.io.take();
        let keep = tcp.keep.take();
        future_to_promise(async move {
            let io = io.ok_or_else(|| js_err("the connection is closed"))?;
            Ok(stop::guarded(handshake(io, keep), stop).await?.into())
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
                let handle = &mut Rc::get_mut(&mut handle).expect("checked alone").0;
                if let AuthResult::Success = handle.authenticate_password(user.clone(), password.clone()).await? {
                    return Ok::<bool, russh::Error>(true);
                }
                let mut reply = handle.authenticate_keyboard_interactive_start(user, None::<String>).await?;
                for _ in 0..3 {
                    match reply {
                        KeyboardInteractiveAuthResponse::Success => return Ok(true),
                        KeyboardInteractiveAuthResponse::Failure { .. } => return Ok(false),
                        KeyboardInteractiveAuthResponse::InfoRequest { prompts, .. } => {
                            let answers = prompts.iter().map(|_| password.clone()).collect();
                            reply = handle.authenticate_keyboard_interactive_respond(answers).await?;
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
                let handle = &mut Rc::get_mut(&mut handle).expect("checked alone").0;
                let hash = if private.algorithm().is_rsa() {
                    handle.best_supported_rsa_hash().await?.flatten()
                } else {
                    None
                };
                let key = PrivateKeyWithHashAlg::new(Arc::new(private), hash);
                Ok::<bool, russh::Error>(matches!(handle.authenticate_publickey(user, key).await?, AuthResult::Success))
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
            let handle = shared_handle(&state)?;
            let channel = handle.0.channel_open_session().await.map_err(ssh_err)?;
            drop(handle);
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

    /// Open an SFTP file browser on this (logged in) connection.
    #[wasm_bindgen(js_name = openSftp)]
    pub fn open_sftp(&self) -> Promise {
        let state = self.0.clone();
        future_to_promise(async move { Ok(sftp::open(state).await?.into()) })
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
