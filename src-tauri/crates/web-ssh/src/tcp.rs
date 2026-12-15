//! A plain byte connection to a host: straight through a Link agent, or
//! through an SSH connection (direct-tcpip). Telnet runs over this.

use std::rc::Rc;

use base64::Engine;
use js_sys::Promise;
use tokio::io::{AsyncRead, AsyncWrite};
use wasm_bindgen::prelude::*;
use wasm_bindgen_futures::future_to_promise;

use crate::{agent, js_err, WebSsh};

/// Anything that carries bytes both ways.
pub(crate) trait Io: AsyncRead + AsyncWrite + Unpin + Send {}
impl<T: AsyncRead + AsyncWrite + Unpin + Send> Io for T {}

pub(crate) type BoxIo = Box<dyn Io>;

/// Keeps what a connection runs through (an SSH hop, say) alive as long as
/// the connection itself.
pub(crate) type Keep = Option<Rc<dyn std::any::Any>>;

pub(crate) fn agent_key(agent_key: &str) -> Result<[u8; 32], JsValue> {
    base64::engine::general_purpose::URL_SAFE_NO_PAD
        .decode(agent_key.trim_end_matches('='))
        .ok()
        .and_then(|k| k.try_into().ok())
        .ok_or_else(|| js_err("invalid agent key"))
}

/// An open byte connection, not used yet. Hand it to `WebTelnet.start`.
#[wasm_bindgen]
pub struct WebTcp {
    pub(crate) io: Option<BoxIo>,
    pub(crate) keep: Keep,
    /// A Proxmox text console (termproxy framing, not Telnet): only ever
    /// made by `WebProxmox.term`.
    pub(crate) proxmox_console: bool,
}

#[wasm_bindgen]
impl WebTcp {
    /// The pass's target, straight through the agent (no SSH). `stop`
    /// ends the attempt (see `stop.rs`).
    pub fn connect(hub_url: String, pass: String, agent_key: String, stop: Option<Promise>) -> Promise {
        future_to_promise(async move {
            let key = self::agent_key(&agent_key)?;
            let stream = crate::stop::guarded(async { agent::connect(&hub_url, &pass, &key).await.map_err(js_err) }, stop).await?;
            Ok(WebTcp { io: Some(Box::new(stream)), keep: None, proxmox_console: false }.into())
        })
    }

    /// `host:port` as seen from the SSH server `via` (like `ssh -W`).
    /// `stop` ends the attempt (see `stop.rs`).
    pub fn through(via: &WebSsh, host: String, port: u16, stop: Option<Promise>) -> Promise {
        let via = via.clone_inner();
        future_to_promise(async move {
            let stream = crate::stop::guarded(crate::open_direct(&via, &host, port), stop).await?;
            let keep: Rc<dyn std::any::Any> = via;
            Ok(WebTcp { io: Some(Box::new(stream)), keep: Some(keep), proxmox_console: false }.into())
        })
    }
}
