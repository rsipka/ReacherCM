//! The web app's Redfish client: the app's (`src-tauri/src/bmc/client.rs`)
//! over [`crate::https`] instead of reqwest. A Redfish login session
//! (`X-Auth-Token`), or HTTP Basic where the BMC has none, and one new
//! login when a token has run out.

use std::cell::RefCell;
use std::time::Duration;

use base64::Engine;
use js_sys::Function;
use serde_json::Value;

pub use super::shared::*;
use crate::https::{Https, HttpsError, Request, Response};

/// An iDRAC can take many seconds for a big collection.
const REQUEST_TIMEOUT: Duration = Duration::from_secs(90);

/// Nothing to keep open in the web app: the connections carry their route.
pub struct Tunnel;

/// Run `job` on its own (a logout that must not hold anything up).
pub fn spawn(job: impl std::future::Future<Output = ()> + 'static) {
    wasm_bindgen_futures::spawn_local(job);
}

#[derive(Debug, Clone)]
enum Auth {
    Token { token: String, location: Option<String> },
    Basic,
}

pub struct Params {
    pub host: String,
    pub port: u16,
    pub username: String,
    pub password: String,
    pub trusted: Vec<String>,
    /// `() => Promise<WebTcp>`: a new connection to the BMC.
    pub opener: Function,
    pub tunnel: Option<Tunnel>,
}

pub struct Redfish {
    pub(crate) https: Https,
    username: String,
    password: String,
    auth: RefCell<Auth>,
}

fn net_error(e: HttpsError) -> BmcError {
    match e {
        HttpsError::UntrustedCert(fp) => BmcError::UntrustedCert(fp),
        HttpsError::Timeout => BmcError::Other("The BMC did not answer in time".into()),
        HttpsError::Other(m) => BmcError::Other(m),
    }
}

impl Redfish {
    pub fn new(p: &Params) -> Result<Self, BmcError> {
        let port = if p.port == 0 { 443 } else { p.port };
        Ok(Self {
            https: Https::new(&p.host, port, p.opener.clone(), p.trusted.clone()),
            username: p.username.clone(),
            password: p.password.clone(),
            auth: RefCell::new(Auth::Basic),
        })
    }

    async fn request(&self, method: &'static str, path: &str, headers: Vec<(String, String)>, body: Option<&Value>) -> Result<Response, BmcError> {
        let mut headers = headers;
        let body = body.map(|b| {
            headers.push(("Content-Type".into(), "application/json".into()));
            serde_json::to_vec(b).unwrap_or_default()
        });
        let req = Request { method, target: path.to_string(), headers, body };
        self.https.send(&req, REQUEST_TIMEOUT).await.map_err(net_error)
    }

    pub async fn login(&self) -> Result<Value, BmcError> {
        let root = self.send("GET", "/redfish/v1/", None, None, false).await?.0;
        if root.get("RedfishVersion").is_none() && root.get("@odata.id").is_none() {
            return Err(BmcError::Other("This address does not answer as a Redfish service".into()));
        }
        let sessions = root["Links"]["Sessions"]["@odata.id"]
            .as_str()
            .filter(|p| valid_path(p))
            .unwrap_or("/redfish/v1/SessionService/Sessions")
            .to_string();
        let body = serde_json::json!({ "UserName": self.username, "Password": self.password });
        let res = self.request("POST", &sessions, Vec::new(), Some(&body)).await?;
        if res.is_success() {
            if let Some(token) = res.header("X-Auth-Token").map(str::to_owned) {
                let location = match res.header("Location").map(|l| self.local_path(l)).filter(|path| valid_path(path)) {
                    Some(path) => Some(path),
                    None => res.json()["@odata.id"].as_str().filter(|path| valid_path(path)).map(str::to_owned),
                };
                *self.auth.borrow_mut() = Auth::Token { token, location };
                return Ok(root);
            }
        } else if res.status == 401 || res.status == 403 {
            return Err(BmcError::Login(error_message(&res.json())));
        }
        *self.auth.borrow_mut() = Auth::Basic;
        match self.send("GET", "/redfish/v1/Systems", None, None, false).await {
            Ok(_) => Ok(root),
            Err(BmcError::Status { code: 401 | 403, message }) => Err(BmcError::Login(message)),
            Err(e) => Err(e),
        }
    }

    /// A `Location` the BMC sent, as a path on this service.
    fn local_path(&self, location: &str) -> String {
        if location.starts_with('/') {
            return location.to_string();
        }
        // An absolute URL: its path (and query).
        match location.split_once("://") {
            Some((_, rest)) => rest.find('/').map(|i| rest[i..].to_string()).unwrap_or_else(|| "/".into()),
            None => location.to_string(),
        }
    }

    pub async fn logout(&self) {
        let auth = self.auth.borrow().clone();
        if let Auth::Token { location: Some(loc), .. } = auth {
            let _ = self.send("DELETE", &loc, None, None, false).await;
        }
        self.https.close();
    }

    async fn send(&self, method: &'static str, path: &str, body: Option<&Value>, if_match: Option<&str>, retry: bool) -> Result<(Value, Response), BmcError> {
        if !valid_path(path) {
            return Err(BmcError::Other(format!("Not a Redfish path: {path}")));
        }
        let auth = self.auth.borrow().clone();
        let mut headers = Vec::new();
        match &auth {
            Auth::Token { token, .. } => headers.push(("X-Auth-Token".to_string(), token.clone())),
            Auth::Basic => {
                let pair = base64::engine::general_purpose::STANDARD.encode(format!("{}:{}", self.username, self.password));
                headers.push(("Authorization".to_string(), format!("Basic {pair}")));
            }
        }
        if let Some(tag) = if_match {
            headers.push(("If-Match".to_string(), tag.to_string()));
        }
        let res = self.request(method, path, headers, body).await?;
        let value = res.json();
        if res.status == 401 && retry && matches!(auth, Auth::Token { .. }) {
            Box::pin(self.login()).await?;
            return Box::pin(self.send(method, path, body, if_match, false)).await;
        }
        if !res.is_success() {
            if needs_licence(&value) {
                return Err(BmcError::Licence(error_message(&value)));
            }
            return Err(BmcError::Status { code: res.status, message: error_message(&value) });
        }
        Ok((value, res))
    }

    pub async fn get(&self, path: &str) -> Result<Value, BmcError> {
        self.send("GET", path, None, None, true).await.map(|(v, _)| v)
    }

    pub async fn get_tagged(&self, path: &str) -> Result<(Value, Option<String>), BmcError> {
        let (v, res) = self.send("GET", path, None, None, true).await?;
        let tag = res.header("ETag").map(str::to_owned).or_else(|| v["@odata.etag"].as_str().map(str::to_owned));
        Ok((v, tag))
    }

    pub async fn post(&self, path: &str, body: &Value) -> Result<Option<String>, BmcError> {
        let (v, _) = self.send("POST", path, Some(body), None, true).await?;
        Ok(Some(error_message(&v)).filter(|m| !m.is_empty()))
    }

    pub async fn post_for(&self, path: &str, body: &Value) -> Result<Value, BmcError> {
        self.send("POST", path, Some(body), None, true).await.map(|(v, _)| v)
    }

    pub async fn web_page_exists(&self, path: &str) -> bool {
        match self.request("GET", path, Vec::new(), None).await {
            Ok(r) => r.status != 404,
            Err(_) => true,
        }
    }

    pub fn base(&self) -> String {
        format!("https://{}", self.https.authority())
    }

    pub fn username(&self) -> &str {
        &self.username
    }

    pub async fn patch(&self, path: &str, body: &Value, etag: Option<&str>) -> Result<(), BmcError> {
        self.send("PATCH", path, Some(body), etag, true).await.map(|_| ())
    }

    pub async fn delete(&self, path: &str) -> Result<(), BmcError> {
        self.send("DELETE", path, None, None, true).await.map(|_| ())
    }

    pub async fn members(&self, path: &str, max: usize) -> Result<Vec<String>, BmcError> {
        Ok(self.collection(path, max).await?.into_iter().filter_map(|m| m["@odata.id"].as_str().map(str::to_owned)).collect())
    }

    pub async fn collection(&self, path: &str, max: usize) -> Result<Vec<Value>, BmcError> {
        let mut out = Vec::new();
        let mut next = Some(path.to_string());
        let mut pages = 0;
        while let Some(p) = next.take() {
            let page = self.get(&p).await?;
            if let Some(m) = page["Members"].as_array() {
                out.extend(m.iter().cloned());
            }
            pages += 1;
            if out.len() >= max || pages >= 50 {
                break;
            }
            next = page["Members@odata.nextLink"].as_str().map(|l| self.local_path(l)).filter(|l| valid_path(l));
        }
        out.truncate(max);
        Ok(out)
    }
}
