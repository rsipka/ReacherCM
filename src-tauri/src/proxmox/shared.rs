//! What the app's Proxmox client and the web app's share: the products,
//! errors, login names and checks that need no network. The web app builds
//! this file into WebAssembly (src-tauri/crates/web-ssh).

use serde_json::Value;

#[derive(Debug, Clone, Copy, PartialEq, Eq, serde::Serialize)]
#[serde(rename_all = "lowercase")]
pub enum Product {
    /// Proxmox Virtual Environment.
    Pve,
    /// Proxmox Backup Server.
    Pbs,
}

impl Product {
    /// What the login cookie is called.
    pub fn cookie(self) -> &'static str {
        match self {
            Product::Pve => "PVEAuthCookie",
            Product::Pbs => "PBSAuthCookie",
        }
    }

    /// The `Authorization` header for an API token: `PVEAPIToken=id=secret`
    /// or `PBSAPIToken=id:secret`.
    pub fn token_header(self, id: &str, secret: &str) -> String {
        match self {
            Product::Pve => format!("PVEAPIToken={id}={secret}"),
            Product::Pbs => format!("PBSAPIToken={id}:{secret}"),
        }
    }

    /// The product a port is the default of: 8007 is Backup Server's.
    pub fn for_port(port: u16) -> Self {
        if port == 8007 { Product::Pbs } else { Product::Pve }
    }
}

#[derive(Debug)]
pub enum ProxmoxError {
    /// TLS refused a certificate nothing trusts; its SHA-256 fingerprint.
    UntrustedCert(String),
    /// A user login is needed and no password is saved.
    PasswordNeeded,
    /// The account has a second factor: a TOTP code (or recovery key) is needed.
    TfaNeeded,
    /// A console needs a user login, and this connection has only a token.
    ConsoleLoginNeeded,
    /// The user name, password, code or token was refused.
    Login(String),
    /// The server answered with an error status.
    Status { code: u16, message: String },
    /// No answer, or one that is not the Proxmox API.
    Other(String),
}

impl std::fmt::Display for ProxmoxError {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        match self {
            ProxmoxError::UntrustedCert(fp) => write!(f, "Untrusted certificate {fp}"),
            ProxmoxError::PasswordNeeded => f.write_str("A password is needed"),
            ProxmoxError::TfaNeeded => f.write_str("A second-factor code is needed"),
            ProxmoxError::ConsoleLoginNeeded => f.write_str("A console needs a user login, not an API token"),
            ProxmoxError::Login(m) if m.is_empty() => f.write_str("Login refused"),
            ProxmoxError::Login(m) => write!(f, "Login refused: {m}"),
            ProxmoxError::Status { code, message } if message.is_empty() => write!(f, "The server answered {code}"),
            ProxmoxError::Status { code, message } => write!(f, "{message} ({code})"),
            ProxmoxError::Other(m) => f.write_str(m),
        }
    }
}

/// What a user login needs.
#[derive(Clone, Default)]
pub struct UserLogin {
    /// `user@realm`.
    pub user: String,
    pub password: String,
    /// A TOTP code, or a recovery key (anything not six digits).
    pub otp: Option<String>,
}

/// The user name with its realm: `alice` and `pam` make `alice@pam`; a name
/// that already names one is kept.
pub fn full_user(username: &str, realm: &str) -> String {
    let u = username.trim();
    let r = realm.trim();
    if u.contains('@') || r.is_empty() { u.to_string() } else { format!("{u}@{r}") }
}

/// The second factor as the server takes it: `totp:123456`, or
/// `recovery:<key>` for anything that is not six digits.
pub fn tfa_answer(code: &str) -> String {
    let c: String = code.chars().filter(|c| !c.is_whitespace()).collect();
    if c.len() == 6 && c.chars().all(|c| c.is_ascii_digit()) { format!("totp:{c}") } else { format!("recovery:{c}") }
}

/// An API path, checked: under `/api2/json`, no way out of it.
pub fn valid_path(path: &str) -> bool {
    path.starts_with("/api2/json/")
        && !path.contains("..")
        && !path.contains('\\')
        && !path.contains("://")
        && !path.chars().any(|c| c.is_control() || c == ' ' || c == '?' || c == '#')
}

/// A host for a URL: an IPv6 address in brackets.
pub fn url_host(host: &str) -> String {
    crate::bmc::shared::url_host(host)
}

/// The message an error answer carries: Proxmox puts it in the status
/// line's reason, and parameter errors in the body's `errors`.
pub fn error_message(reason: Option<&str>, body: &Value) -> String {
    let mut parts = Vec::new();
    if let Some(r) = reason.map(str::trim).filter(|r| !r.is_empty()) {
        parts.push(r.to_string());
    }
    if let Some(m) = body["message"].as_str().map(str::trim).filter(|m| !m.is_empty()) {
        if !parts.iter().any(|p| p == m) {
            parts.push(m.to_string());
        }
    }
    if let Some(errs) = body["errors"].as_object() {
        let mut list: Vec<String> = errs.iter().map(|(k, v)| format!("{k}: {}", v.as_str().unwrap_or_default().trim())).collect();
        list.sort();
        parts.extend(list);
    }
    parts.join(" · ")
}

#[cfg(test)]
mod tests {
    use super::*;
    use serde_json::json;

    #[test]
    fn user_names_get_their_realm() {
        assert_eq!(full_user("alice", "pam"), "alice@pam");
        assert_eq!(full_user(" backup ", "pbs"), "backup@pbs");
        assert_eq!(full_user("admin@ldap", "pam"), "admin@ldap");
        assert_eq!(full_user("root", ""), "root");
    }

    #[test]
    fn second_factor_answers() {
        assert_eq!(tfa_answer("123 456"), "totp:123456");
        assert_eq!(tfa_answer("abcd-efgh-ijkl"), "recovery:abcd-efgh-ijkl");
        assert_eq!(tfa_answer("1234567"), "recovery:1234567");
    }

    #[test]
    fn token_headers() {
        assert_eq!(Product::Pve.token_header("u@pam!t", "s"), "PVEAPIToken=u@pam!t=s");
        assert_eq!(Product::Pbs.token_header("u@pbs!t", "s"), "PBSAPIToken=u@pbs!t:s");
        assert_eq!(Product::for_port(8007), Product::Pbs);
        assert_eq!(Product::for_port(8006), Product::Pve);
        assert_eq!(Product::for_port(443), Product::Pve);
    }

    #[test]
    fn paths_stay_in_the_api() {
        assert!(valid_path("/api2/json/cluster/resources"));
        assert!(valid_path("/api2/json/nodes/pve1/tasks/UPID:pve1:00001:0001:6500:qmstart:100:root@pam:/log"));
        assert!(!valid_path("/api2/json/../../etc"));
        assert!(!valid_path("/other"));
        assert!(!valid_path("/api2/json/x?y=1"));
        assert!(!valid_path("/api2/json/x http://evil"));
        assert!(!valid_path("/api2/json/x\nHost: evil"));
    }

    #[test]
    fn error_messages() {
        let body = json!({"data": null, "errors": {"vmid": "invalid format", "node": "missing"}});
        assert_eq!(error_message(Some("Parameter verification failed."), &body), "Parameter verification failed. · node: missing · vmid: invalid format");
        assert_eq!(error_message(Some("Permission check failed (/vms/100, VM.PowerMgmt)"), &json!({"data": null})), "Permission check failed (/vms/100, VM.PowerMgmt)");
        assert_eq!(error_message(None, &json!({"message": "x"})), "x");
        assert_eq!(error_message(None, &Value::Null), "");
    }
}
