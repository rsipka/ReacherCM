//! The web app's Proxmox client: the app's (`src-tauri/src/proxmox/
//! client.rs`) over [`crate::https`] instead of reqwest. Same logins: an
//! API token in a header, or a user login's ticket as a cookie with a CSRF
//! token on changes, renewed before its two hours run out.

use std::cell::RefCell;
use std::time::Duration;

use serde_json::{json, Value};

pub use super::shared::*;
use crate::https::{encode, Https, HttpsError, Request};
use crate::timer::now_ms;

const REQUEST_TIMEOUT: Duration = Duration::from_secs(60);
/// A ticket lasts two hours; it is renewed once it is older than this.
const RENEW_AFTER_MS: f64 = 60.0 * 60.0 * 1000.0;

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Method {
    GET,
    POST,
    PUT,
    DELETE,
}

impl Method {
    fn as_str(self) -> &'static str {
        match self {
            Method::GET => "GET",
            Method::POST => "POST",
            Method::PUT => "PUT",
            Method::DELETE => "DELETE",
        }
    }
}

/// A user login's ticket.
#[derive(Clone)]
pub struct Ticket {
    pub ticket: String,
    pub csrf: String,
    /// `user@realm`, as the server wrote it.
    pub user: String,
    at: f64,
}

#[derive(Clone)]
pub enum Auth {
    Token { header: String },
    Ticket(Ticket),
}

pub struct Client {
    pub(crate) https: Https,
    pub host: String,
    pub port: u16,
    pub product: Product,
    auth: RefCell<Option<Auth>>,
    console: RefCell<Option<Ticket>>,
}

fn net_error(e: HttpsError) -> ProxmoxError {
    match e {
        HttpsError::UntrustedCert(fp) => ProxmoxError::UntrustedCert(fp),
        HttpsError::Timeout => ProxmoxError::Other("The server did not answer in time".into()),
        HttpsError::Other(m) => ProxmoxError::Other(m),
    }
}

/// A reason of the server's own: a standard one says nothing the status does not.
fn own_reason(status: u16, reason: &str) -> Option<String> {
    let standard = tokio_tungstenite::tungstenite::http::StatusCode::from_u16(status)
        .ok()
        .and_then(|s| s.canonical_reason())
        .is_some_and(|r| r.eq_ignore_ascii_case(reason.trim()));
    (!standard && !reason.trim().is_empty()).then(|| reason.to_string())
}

impl Client {
    pub fn new(https: Https, product: Product) -> Self {
        Self { host: https.host().to_string(), port: https.port(), https, product, auth: RefCell::new(None), console: RefCell::new(None) }
    }

    /// The web app always goes through a Link agent: a browser tab of the
    /// server's own pages would not go the same way.
    pub fn route(&self) -> Option<&()> {
        Some(&())
    }

    async fn raw(&self, method: Method, target: String, headers: Vec<(String, String)>, body: Option<&Value>) -> Result<(u16, Option<String>, Value), ProxmoxError> {
        let mut headers = headers;
        let body = body.map(|b| {
            headers.push(("Content-Type".into(), "application/json".into()));
            serde_json::to_vec(b).unwrap_or_default()
        });
        let req = Request { method: method.as_str(), target, headers, body };
        let res = self.https.send(&req, REQUEST_TIMEOUT).await.map_err(net_error)?;
        Ok((res.status, own_reason(res.status, &res.reason), res.json()))
    }

    pub async fn ticket_login(&self, login: &UserLogin) -> Result<Ticket, ProxmoxError> {
        if login.password.is_empty() {
            return Err(ProxmoxError::PasswordNeeded);
        }
        let first = self.raw_ticket(&json!({ "username": login.user, "password": login.password, "new-format": 1 })).await?;
        let needs_tfa = first["NeedTFA"].as_i64().unwrap_or(0) != 0 || first["NeedTFA"].as_bool().unwrap_or(false);
        let data = if needs_tfa {
            let Some(code) = login.otp.as_deref().map(str::trim).filter(|c| !c.is_empty()) else {
                return Err(ProxmoxError::TfaNeeded);
            };
            let challenge = first["ticket"].as_str().unwrap_or_default();
            self.raw_ticket(&json!({ "username": login.user, "password": tfa_answer(code), "tfa-challenge": challenge })).await?
        } else {
            first
        };
        ticket_from(&data, &login.user)
    }

    async fn raw_ticket(&self, body: &Value) -> Result<Value, ProxmoxError> {
        let (status, reason, body) = self.raw(Method::POST, "/api2/json/access/ticket".into(), Vec::new(), Some(body)).await?;
        if status == 401 || status == 403 {
            return Err(ProxmoxError::Login(error_message(reason.as_deref(), &body).replace("authentication failure", "wrong user name, password or code")));
        }
        if !(200..300).contains(&status) {
            return Err(ProxmoxError::Status { code: status, message: error_message(reason.as_deref(), &body) });
        }
        if body["data"].is_null() {
            return Err(ProxmoxError::Other("This address does not answer as a Proxmox server".into()));
        }
        Ok(body["data"].clone())
    }

    pub async fn set_auth(&self, auth: Auth) {
        if let Auth::Ticket(t) = &auth {
            *self.console.borrow_mut() = Some(t.clone());
        }
        *self.auth.borrow_mut() = Some(auth);
    }

    pub async fn uses_token(&self) -> bool {
        matches!(*self.auth.borrow(), Some(Auth::Token { .. }))
    }

    pub async fn console_ticket(&self) -> Option<Ticket> {
        let current = self.console.borrow().clone()?;
        if now_ms() - current.at < RENEW_AFTER_MS {
            return Some(current);
        }
        match self.renew(&current).await {
            Ok(t) => {
                *self.console.borrow_mut() = Some(t.clone());
                if let Some(Auth::Ticket(a)) = self.auth.borrow_mut().as_mut() {
                    if a.user == t.user {
                        *a = t.clone();
                    }
                }
                Some(t)
            }
            Err(_) => {
                *self.console.borrow_mut() = None;
                None
            }
        }
    }

    pub async fn set_console(&self, t: Ticket) {
        *self.console.borrow_mut() = Some(t);
    }

    async fn renew(&self, t: &Ticket) -> Result<Ticket, ProxmoxError> {
        let data = self.raw_ticket(&json!({ "username": t.user, "password": t.ticket })).await?;
        ticket_from(&data, &t.user)
    }

    async fn api_auth(&self) -> Result<Auth, ProxmoxError> {
        let auth = self.auth.borrow().clone().ok_or_else(|| ProxmoxError::Other("Not logged in".into()))?;
        if let Auth::Ticket(t) = &auth {
            if now_ms() - t.at >= RENEW_AFTER_MS {
                let fresh = self.renew(t).await?;
                *self.auth.borrow_mut() = Some(Auth::Ticket(fresh.clone()));
                *self.console.borrow_mut() = Some(fresh.clone());
                return Ok(Auth::Ticket(fresh));
            }
        }
        Ok(auth)
    }

    /// The cookie a ticket goes as.
    pub fn cookie(&self, t: &Ticket) -> String {
        format!("{}={}", self.product.cookie(), t.ticket)
    }

    pub async fn send_as(&self, auth: Option<&Auth>, method: Method, path: &str, query: &[(&str, String)], body: Option<&Value>) -> Result<Value, ProxmoxError> {
        if !valid_path(path) {
            return Err(ProxmoxError::Other(format!("Not an API path: {path}")));
        }
        let auth = match auth {
            Some(a) => a.clone(),
            None => self.api_auth().await?,
        };
        let mut target = path.to_string();
        if !query.is_empty() {
            let q: Vec<String> = query.iter().map(|(k, v)| format!("{}={}", encode(k), encode(v))).collect();
            target = format!("{target}?{}", q.join("&"));
        }
        let mut headers = Vec::new();
        match &auth {
            Auth::Token { header } => headers.push(("Authorization".to_string(), header.clone())),
            Auth::Ticket(t) => {
                headers.push(("Cookie".to_string(), self.cookie(t)));
                if method != Method::GET {
                    headers.push(("CSRFPreventionToken".to_string(), t.csrf.clone()));
                }
            }
        }
        let (status, reason, value) = self.raw(method, target, headers, body).await?;
        if status == 401 {
            return Err(ProxmoxError::Login(error_message(reason.as_deref(), &value)));
        }
        if !(200..300).contains(&status) {
            return Err(ProxmoxError::Status { code: status, message: error_message(reason.as_deref(), &value) });
        }
        Ok(value["data"].clone())
    }

    pub async fn get(&self, path: &str) -> Result<Value, ProxmoxError> {
        self.send_as(None, Method::GET, path, &[], None).await
    }

    pub async fn get_q(&self, path: &str, query: &[(&str, String)]) -> Result<Value, ProxmoxError> {
        self.send_as(None, Method::GET, path, query, None).await
    }

    pub async fn post(&self, path: &str, body: &Value) -> Result<Value, ProxmoxError> {
        self.send_as(None, Method::POST, path, &[], Some(body)).await
    }

    pub async fn delete(&self, path: &str) -> Result<Value, ProxmoxError> {
        self.send_as(None, Method::DELETE, path, &[], None).await
    }
}

fn ticket_from(data: &Value, user: &str) -> Result<Ticket, ProxmoxError> {
    let ticket = data["ticket"].as_str().filter(|t| !t.is_empty()).ok_or_else(|| ProxmoxError::Login("No ticket in the answer".into()))?;
    let csrf = data["CSRFPreventionToken"].as_str().unwrap_or_default();
    Ok(Ticket {
        ticket: ticket.to_string(),
        csrf: csrf.to_string(),
        user: data["username"].as_str().filter(|u| !u.is_empty()).unwrap_or(user).to_string(),
        at: now_ms(),
    })
}
