//! `WebBmc`: a server management session in the web app, with the app's
//! own code (`src-tauri/src/bmc/conn.rs`, `model.rs`) over HTTPS through a
//! Reacher Link agent. Commands carry the names and arguments of the app's
//! (`src-tauri/src/ipc/session_bmc_cmds.rs`) and fail with the same codes.

use std::rc::Rc;
use std::sync::Arc;

use js_sys::{Function, Promise};
use serde::Deserialize;
use serde_json::Value;
use wasm_bindgen::prelude::*;
use wasm_bindgen_futures::future_to_promise;

use super::{BmcConn, BmcError, Params};
use crate::js_err;

const PASSWORD_NEEDED: &str = "BMC_PASSWORD_NEEDED";
const UNTRUSTED_CERT: &str = "BMC_UNTRUSTED_CERT:";
const LOGIN_REFUSED: &str = "BMC_LOGIN_REFUSED:";
const LICENCE: &str = "BMC_LICENCE:";

fn err(e: BmcError) -> JsValue {
    js_err(match e {
        BmcError::UntrustedCert(fp) => format!("{UNTRUSTED_CERT}{fp}"),
        BmcError::Login(m) => format!("{LOGIN_REFUSED}{m}"),
        BmcError::Licence(m) => format!("{LICENCE}{m}"),
        other => other.to_string(),
    })
}

#[derive(Deserialize)]
#[serde(rename_all = "camelCase")]
struct Session {
    host: String,
    #[serde(default)]
    port: u16,
    #[serde(default)]
    username: String,
    #[serde(default)]
    password: String,
    #[serde(default)]
    trusted: Vec<String>,
}

/// One logged-in BMC.
#[wasm_bindgen]
pub struct WebBmc(Rc<Arc<BmcConn>>);

fn to_js<T: serde::Serialize>(value: &T) -> Result<JsValue, JsValue> {
    let text = serde_json::to_string(value).map_err(js_err)?;
    js_sys::JSON::parse(&text)
}

fn arg<T: for<'de> Deserialize<'de>>(args: &Value, key: &str) -> Result<T, JsValue> {
    serde_json::from_value(args.get(key).cloned().unwrap_or(Value::Null)).map_err(|e| js_err(format!("{key}: {e}")))
}

#[wasm_bindgen]
impl WebBmc {
    /// Log in to the BMC of `session` (JSON: host, port, username,
    /// password, trusted) through connections from `opener`
    /// (`() => Promise<WebTcp>`). `password` typed in now wins over the
    /// saved one. Fails as the app's `bmc_connect` does.
    pub fn connect(session: String, opener: Function, password: Option<String>) -> Promise {
        future_to_promise(async move {
            let session: Session = serde_json::from_str(&session).map_err(js_err)?;
            let password = password.filter(|p| !p.is_empty()).unwrap_or(session.password);
            if password.is_empty() {
                return Err(js_err(PASSWORD_NEEDED));
            }
            let params = Params {
                host: session.host,
                port: session.port,
                username: session.username,
                password,
                trusted: session.trusted,
                opener,
                tunnel: None,
            };
            let conn = BmcConn::open(params).await.map_err(err)?;
            Ok(WebBmc(Rc::new(Arc::new(conn))).into())
        })
    }

    /// What connecting found (the app's `Opened`).
    pub fn opened(&self) -> Result<JsValue, JsValue> {
        to_js(&self.0.opened())
    }

    /// One of the app's page commands (`bmc_overview`, ...), with its
    /// arguments as the page sends them; resolves to its answer.
    pub fn call(&self, command: String, args: JsValue) -> Promise {
        let c: Arc<BmcConn> = (*self.0).clone();
        future_to_promise(async move {
            let args: Value = if args.is_undefined() || args.is_null() {
                Value::Null
            } else {
                serde_json::from_str(&String::from(js_sys::JSON::stringify(&args)?)).map_err(js_err)?
            };
            let s = |k: &str| arg::<String>(&args, k);
            match command.as_str() {
                "bmc_overview" => to_js(&c.overview().await.map_err(err)?),
                "bmc_sensors" => to_js(&c.sensors().await.map_err(err)?),
                "bmc_hardware" => to_js(&c.hardware().await.map_err(err)?),
                "bmc_log_services" => to_js(&c.log_services().await.map_err(err)?),
                "bmc_log_entries" => to_js(&c.log_entries(&s("path")?).await.map_err(err)?),
                "bmc_log_clear" => to_js(&c.log_clear(&s("path")?).await.map_err(err)?),
                "bmc_jobs" => to_js(&c.jobs().await.map_err(err)?),
                "bmc_virtual_media" => to_js(&c.virtual_media().await.map_err(err)?),
                "bmc_power" => to_js(&c.power(&s("resetType")?).await.map_err(err)?),
                "bmc_boot_once" => to_js(&c.boot_once(&s("target")?).await.map_err(err)?),
                "bmc_identify" => to_js(&c.identify(arg::<bool>(&args, "on")?).await.map_err(err)?),
                "bmc_media_insert" => to_js(&c.media_insert(&s("path")?, &s("image")?).await.map_err(err)?),
                "bmc_media_eject" => to_js(&c.media_eject(&s("path")?).await.map_err(err)?),
                "bmc_reset_bmc" => to_js(&c.reset_bmc().await.map_err(err)?),
                other => Err(js_err(format!("{other} is not in the web app"))),
            }
        })
    }

    /// Log out of the BMC (it has only a few login slots).
    pub fn close(&self) -> Promise {
        let c: Arc<BmcConn> = (*self.0).clone();
        future_to_promise(async move {
            c.client.logout().await;
            Ok(JsValue::UNDEFINED)
        })
    }
}
