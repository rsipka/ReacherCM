//! `WebProxmox`: a Proxmox session in the web app, with the app's own code
//! (`src-tauri/src/proxmox/conn.rs`, `pbs.rs`, `model.rs`) over HTTPS
//! through a Reacher Link agent. The page's commands carry the names and
//! arguments of the app's (`src-tauri/src/ipc/session_proxmox_cmds.rs`),
//! and fail with the same codes, so its Proxmox pages run unchanged.

use std::rc::Rc;

use js_sys::{Function, Promise};
use serde::Deserialize;
use serde_json::Value;
use wasm_bindgen::prelude::*;
use wasm_bindgen_futures::future_to_promise;

use super::client::{full_user, Auth, Client, Product, ProxmoxError, UserLogin};
use super::{pbs, ws, ConsoleTarget, ProxmoxConn};
use crate::https::Https;
use crate::js_err;
use crate::tcp::WebTcp;

const PASSWORD_NEEDED: &str = "PVE_PASSWORD_NEEDED";
const TFA_NEEDED: &str = "PVE_TFA_NEEDED";
const CONSOLE_LOGIN: &str = "PVE_CONSOLE_LOGIN";
const UNTRUSTED_CERT: &str = "PVE_UNTRUSTED_CERT:";
const LOGIN_REFUSED: &str = "PVE_LOGIN_REFUSED:";

fn err(e: ProxmoxError) -> JsValue {
    js_err(match e {
        ProxmoxError::UntrustedCert(fp) => format!("{UNTRUSTED_CERT}{fp}"),
        ProxmoxError::PasswordNeeded => PASSWORD_NEEDED.into(),
        ProxmoxError::TfaNeeded => TFA_NEEDED.into(),
        ProxmoxError::ConsoleLoginNeeded => CONSOLE_LOGIN.into(),
        ProxmoxError::Login(m) => format!("{LOGIN_REFUSED}{m}"),
        other => other.to_string(),
    })
}

/// The session's settings as the page hands them over.
#[derive(Deserialize)]
#[serde(rename_all = "camelCase")]
struct Session {
    id: String,
    host: String,
    #[serde(default)]
    port: u16,
    #[serde(default)]
    username: String,
    /// The saved password, if any.
    #[serde(default)]
    password: String,
    #[serde(default)]
    realm: Option<String>,
    #[serde(default)]
    token_id: Option<String>,
    #[serde(default)]
    token_secret: Option<String>,
    /// Certificate fingerprints the session and this browser trust.
    #[serde(default)]
    trusted: Vec<String>,
}

impl Session {
    fn realm(&self) -> &str {
        self.realm.as_deref().map(str::trim).filter(|r| !r.is_empty()).unwrap_or("pam")
    }

    fn token(&self) -> Option<(&str, &str)> {
        let id = self.token_id.as_deref().map(str::trim).filter(|s| !s.is_empty())?;
        let secret = self.token_secret.as_deref().map(str::trim).filter(|s| !s.is_empty())?;
        Some((id, secret))
    }
}

struct Inner {
    conn: ProxmoxConn,
    session: Session,
}

/// One logged-in Proxmox VE or Backup Server.
#[wasm_bindgen]
pub struct WebProxmox(Rc<Inner>);

fn to_js<T: serde::Serialize>(value: &T) -> Result<JsValue, JsValue> {
    let text = serde_json::to_string(value).map_err(js_err)?;
    js_sys::JSON::parse(&text)
}

fn arg<T: for<'de> Deserialize<'de>>(args: &Value, key: &str) -> Result<T, JsValue> {
    serde_json::from_value(args.get(key).cloned().unwrap_or(Value::Null)).map_err(|e| js_err(format!("{key}: {e}")))
}

#[wasm_bindgen]
impl WebProxmox {
    /// Log in to the session described by `session` (JSON: id, host, port,
    /// username, password, realm, tokenId, tokenSecret, trusted). `opener`
    /// gives a new connection to the server (`() => Promise<WebTcp>`).
    /// `password` typed in now wins over the saved one; `otp` is the
    /// second factor. Fails as the app's `proxmox_connect` does.
    pub fn connect(session: String, opener: Function, password: Option<String>, otp: Option<String>) -> Promise {
        future_to_promise(async move {
            let session: Session = serde_json::from_str(&session).map_err(js_err)?;
            let product = Product::for_port(session.port);
            let port = match session.port {
                0 if product == Product::Pbs => 8007,
                0 => 8006,
                p => p,
            };
            let client = Client::new(Https::new(&session.host, port, opener, session.trusted.clone()), product);
            let (auth, user) = match session.token() {
                Some((token_id, secret)) => {
                    if !super::valid_token_id(token_id) {
                        return Err(js_err("The API token id looks like user@realm!name"));
                    }
                    (Auth::Token { header: client.product.token_header(token_id, secret) }, token_id.to_string())
                }
                None => {
                    let password = password.filter(|p| !p.is_empty()).unwrap_or_else(|| session.password.clone());
                    let user = full_user(&session.username, session.realm());
                    let ticket = client.ticket_login(&UserLogin { user, password, otp }).await.map_err(err)?;
                    let user = ticket.user.clone();
                    (Auth::Ticket(ticket), user)
                }
            };
            let conn = ProxmoxConn::open(client, session.id.clone(), auth, user).await.map_err(err)?;
            Ok(WebProxmox(Rc::new(Inner { conn, session })).into())
        })
    }

    /// What connecting found (the app's `Opened`).
    pub fn opened(&self) -> Promise {
        let me = self.0.clone();
        future_to_promise(async move { to_js(&me.conn.opened().await) })
    }

    /// The user login the consoles need, for a connection made with a token.
    #[wasm_bindgen(js_name = consoleLogin)]
    pub fn console_login(&self, password: Option<String>, otp: Option<String>) -> Promise {
        let me = self.0.clone();
        future_to_promise(async move {
            if me.session.username.trim().is_empty() {
                return Err(js_err("The consoles need a user login: add the user name to the session"));
            }
            let password = password.filter(|p| !p.is_empty()).unwrap_or_else(|| me.session.password.clone());
            let user = full_user(&me.session.username, me.session.realm());
            let ticket = me.conn.client.ticket_login(&UserLogin { user, password, otp }).await.map_err(err)?;
            me.conn.client.set_console(ticket).await;
            Ok(JsValue::UNDEFINED)
        })
    }

    /// One of the app's page commands (`proxmox_overview`, ...), with its
    /// arguments as the page sends them; resolves to its answer.
    pub fn call(&self, command: String, args: JsValue) -> Promise {
        let me = self.0.clone();
        future_to_promise(async move {
            let args: Value = if args.is_undefined() || args.is_null() {
                Value::Null
            } else {
                serde_json::from_str(&String::from(js_sys::JSON::stringify(&args)?)).map_err(js_err)?
            };
            let c = &me.conn;
            let s = |k: &str| arg::<String>(&args, k);
            let n = |k: &str| arg::<u32>(&args, k);
            match command.as_str() {
                "proxmox_console_ready" => Ok(c.client.console_ticket().await.is_some().into()),
                "proxmox_overview" => to_js(&c.overview().await.map_err(err)?),
                "proxmox_resources" => to_js(&c.resources().await.map_err(err)?),
                "proxmox_guest" => to_js(&c.guest(&s("node")?, &s("kind")?, n("vmid")?).await.map_err(err)?),
                "proxmox_guest_action" => to_js(&c.guest_action(&s("node")?, &s("kind")?, n("vmid")?, &s("action")?).await.map_err(err)?),
                "proxmox_snapshot_create" => to_js(
                    &c.snapshot_create(&s("node")?, &s("kind")?, n("vmid")?, &s("name")?, &s("description")?, arg::<bool>(&args, "vmstate")?)
                        .await
                        .map_err(err)?,
                ),
                "proxmox_snapshot_rollback" => to_js(&c.snapshot_rollback(&s("node")?, &s("kind")?, n("vmid")?, &s("name")?).await.map_err(err)?),
                "proxmox_snapshot_delete" => to_js(&c.snapshot_delete(&s("node")?, &s("kind")?, n("vmid")?, &s("name")?).await.map_err(err)?),
                "proxmox_node_action" => to_js(&c.node_action(&s("node")?, &s("command")?).await.map_err(err)?),
                "proxmox_tasks" => to_js(&c.tasks().await.map_err(err)?),
                "proxmox_task_log" => to_js(&c.task_log(&s("node")?, &s("upid")?, arg::<u64>(&args, "start")?).await.map_err(err)?),
                "proxmox_task_stop" => to_js(&c.task_stop(&s("node")?, &s("upid")?).await.map_err(err)?),
                "proxmox_pbs_overview" => to_js(&c.pbs_overview().await.map_err(err)?),
                "proxmox_pbs_namespaces" => to_js(&c.pbs_namespaces(&s("store")?).await.map_err(err)?),
                "proxmox_pbs_groups" => to_js(&c.pbs_groups(&s("store")?, &s("ns")?).await.map_err(err)?),
                "proxmox_pbs_snapshots" => to_js(&c.pbs_snapshots(&s("store")?, &s("ns")?, &s("kind")?, &s("id")?).await.map_err(err)?),
                "proxmox_pbs_gc" => to_js(&c.pbs_gc(&s("store")?).await.map_err(err)?),
                "proxmox_pbs_verify" => {
                    let kind: Option<String> = arg(&args, "kind")?;
                    let id: Option<String> = arg(&args, "id")?;
                    let time: Option<u64> = arg(&args, "time")?;
                    let backup = match (kind.as_deref(), id.as_deref(), time) {
                        (Some(k), Some(i), Some(t)) => Some((k, i, t)),
                        (None, None, None) => None,
                        _ => return Err(js_err("Name the whole backup to verify")),
                    };
                    to_js(&c.pbs_verify(&s("store")?, &s("ns")?, backup).await.map_err(err)?)
                }
                "proxmox_pbs_protect" => to_js(
                    &c.pbs_protect(&s("store")?, &s("ns")?, &s("kind")?, &s("id")?, arg::<u64>(&args, "time")?, arg::<bool>(&args, "protected")?)
                        .await
                        .map_err(err)?,
                ),
                "proxmox_pbs_forget" => to_js(&c.pbs_forget(&s("store")?, &s("ns")?, &s("kind")?, &s("id")?, arg::<u64>(&args, "time")?).await.map_err(err)?),
                "proxmox_pbs_prune_group" => {
                    let keep: pbs::KeepOptions = arg(&args, "keep")?;
                    to_js(&c.pbs_prune_group(&s("store")?, &s("ns")?, &s("kind")?, &s("id")?, &keep, arg::<bool>(&args, "dryRun")?).await.map_err(err)?)
                }
                "proxmox_pbs_prune_store" => {
                    let keep: pbs::KeepOptions = arg(&args, "keep")?;
                    to_js(&c.pbs_prune_store(&s("store")?, &s("ns")?, &keep).await.map_err(err)?)
                }
                "proxmox_pbs_jobs" => to_js(&c.pbs_jobs().await.map_err(err)?),
                "proxmox_pbs_run_job" => to_js(&c.pbs_run_job(&s("kind")?, &s("id")?).await.map_err(err)?),
                other => Err(js_err(format!("{other} is not in the web app"))),
            }
        })
    }

    /// A guest's display: resolves to `{ tcp, password }`, the console's
    /// stream for `WebVnc.start` and its VNC password. `stop` (see stop.rs)
    /// ends it while it opens: the tab closed.
    pub fn vnc(&self, target: JsValue, stop: Option<Promise>) -> Promise {
        let me = self.0.clone();
        future_to_promise(async move {
            let t = console_target(&me, target)?;
            let (link, password) = crate::stop::guarded(async { me.conn.vnc(&t).await.map_err(err) }, stop).await?;
            let out = js_sys::Object::new();
            js_sys::Reflect::set(&out, &"tcp".into(), &stream(link, false).into())?;
            js_sys::Reflect::set(&out, &"password".into(), &password.into())?;
            Ok(out.into())
        })
    }

    /// A text console (a container's, a VM's serial port, a node's shell),
    /// logged in: its stream for `WebTelnet.start` (termproxy framing).
    /// `stop` as for `vnc`.
    pub fn term(&self, target: JsValue, stop: Option<Promise>) -> Promise {
        let me = self.0.clone();
        future_to_promise(async move {
            let t = console_target(&me, target)?;
            let link = crate::stop::guarded(async { me.conn.term(&t).await.map_err(err) }, stop).await?;
            Ok(stream(link, true).into())
        })
    }

    /// Drop the connections (the login stays valid until it runs out).
    pub fn close(&self) {
        self.0.conn.client.https.close();
    }
}

fn console_target(me: &Inner, target: JsValue) -> Result<ConsoleTarget, JsValue> {
    let mut value: Value = serde_json::from_str(&String::from(js_sys::JSON::stringify(&target)?)).map_err(js_err)?;
    value["sessionId"] = Value::String(me.session.id.clone());
    serde_json::from_value(value).map_err(js_err)
}

fn stream(link: ws::WsLink, proxmox_console: bool) -> WebTcp {
    WebTcp { io: Some(Box::new(link.link)), keep: link.keep, proxmox_console }
}
