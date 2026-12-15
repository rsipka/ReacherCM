//! What the app's Redfish client and the web app's share: errors, path
//! checks and error messages, nothing that needs the network. The web app
//! builds this file into WebAssembly (src-tauri/crates/web-ssh).

use serde_json::Value;

#[derive(Debug)]
pub enum BmcError {
    /// TLS refused a certificate nothing trusts; its SHA-256 fingerprint.
    UntrustedCert(String),
    /// The user name or password was refused.
    Login(String),
    /// The BMC needs a licence (iDRAC Enterprise, iLO Advanced, XCC
    /// Advanced, Supermicro's OOB key...) for this; its own message.
    Licence(String),
    /// The BMC answered with an error status.
    Status { code: u16, message: String },
    /// No answer, or one that is not Redfish.
    Other(String),
}

impl std::fmt::Display for BmcError {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        match self {
            BmcError::UntrustedCert(fp) => write!(f, "Untrusted certificate {fp}"),
            BmcError::Login(m) => write!(f, "Login refused: {m}"),
            BmcError::Licence(m) => write!(f, "The controller needs a licence for this: {m}"),
            BmcError::Status { code, message } if message.is_empty() => write!(f, "The BMC answered {code}"),
            BmcError::Status { code, message } => write!(f, "{message} ({code})"),
            BmcError::Other(m) => f.write_str(m),
        }
    }
}

impl BmcError {
    pub fn is_not_found(&self) -> bool {
        matches!(self, BmcError::Status { code: 404 | 405 | 501, .. })
    }
}

/// A Redfish resource path as the BMC wrote it (`/redfish/v1/...`), checked
/// so that nothing outside the service is ever requested.
pub fn valid_path(path: &str) -> bool {
    path.starts_with("/redfish/v1")
        && !path.contains("..")
        && !path.contains('\\')
        && !path.chars().any(|c| c.is_control() || c == ' ')
        && !path.contains("://")
}

/// A host for a URL: an IPv6 address in brackets.
pub fn url_host(host: &str) -> String {
    let h = host.trim().trim_matches(['[', ']']);
    if h.contains(':') { format!("[{h}]") } else { h.to_string() }
}

/// Whether a Redfish error says a licence is missing: Dell's LIC messages,
/// HPE's LicenseKeyRequired, Lenovo's and Supermicro's wording.
pub fn needs_licence(body: &Value) -> bool {
    let err = &body["error"];
    let ids = err["@Message.ExtendedInfo"]
        .as_array()
        .map(|a| a.iter().filter_map(|i| i["MessageId"].as_str()).map(str::to_owned).collect::<Vec<_>>())
        .unwrap_or_default();
    let text = format!("{} {}", error_message(body), err["code"].as_str().unwrap_or_default()).to_ascii_lowercase();
    ids.iter().any(|id| id.contains("License") || id.contains("Licence") || id.split('.').next_back().is_some_and(|l| l.starts_with("LIC")))
        || text.contains("license")
        || text.contains("licence")
}

/// The message a Redfish error body carries, or nothing.
pub fn error_message(body: &Value) -> String {
    let err = &body["error"];
    let ext: Vec<String> = err["@Message.ExtendedInfo"]
        .as_array()
        .map(|a| a.iter().filter_map(|i| i["Message"].as_str().map(str::to_owned)).collect())
        .unwrap_or_default();
    if !ext.is_empty() {
        return ext.join(" ");
    }
    err["message"].as_str().unwrap_or_default().to_string()
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn paths_stay_in_the_service() {
        assert!(valid_path("/redfish/v1/Systems/1"));
        assert!(valid_path("/redfish/v1/Managers/iDRAC.Embedded.1/LogServices/Sel/Entries?$skip=50"));
        assert!(!valid_path("/redfish/v1/../../etc/passwd"));
        assert!(!valid_path("/other"));
        assert!(!valid_path("/redfish/v1/x http://evil"));
        assert!(!valid_path("/redfish/v1/x\nHost: evil"));
    }

    #[test]
    fn ipv6_hosts_get_brackets() {
        assert_eq!(url_host("fe80::1"), "[fe80::1]");
        assert_eq!(url_host("[fe80::1]"), "[fe80::1]");
        assert_eq!(url_host("10.0.0.5"), "10.0.0.5");
    }

    #[test]
    fn redfish_error_messages() {
        let body = serde_json::json!({"error": {"code": "Base.1.0.GeneralError", "message": "A general error.",
            "@Message.ExtendedInfo": [{"Message": "The request failed due to an internal service error."}]}});
        assert_eq!(error_message(&body), "The request failed due to an internal service error.");
        let lic = serde_json::json!({"error": {"@Message.ExtendedInfo": [{"MessageId": "iLO.2.14.LicenseKeyRequired", "Message": "An iLO Advanced license is required."}]}});
        assert!(needs_licence(&lic));
        let dell = serde_json::json!({"error": {"@Message.ExtendedInfo": [{"MessageId": "IDRAC.2.8.LIC501", "Message": "Unable to complete the operation."}]}});
        assert!(needs_licence(&dell));
        let smc = serde_json::json!({"error": {"message": "Not licensed to perform this request. The following licenses SFT-DCMS-SINGLE were needed"}});
        assert!(needs_licence(&smc));
        assert!(!needs_licence(&serde_json::json!({"error": {"message": "Bad thing"}})));
        let plain = serde_json::json!({"error": {"message": "Bad thing"}});
        assert_eq!(error_message(&plain), "Bad thing");
        assert_eq!(error_message(&Value::Null), "");
    }
}
