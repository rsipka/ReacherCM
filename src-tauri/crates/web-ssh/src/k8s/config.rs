//! A kubeconfig's context, read the way `kubectl` reads it: the API
//! server, its CA (and only it, when one is named), the user's token,
//! basic login or client certificate. What a browser cannot do is refused
//! with a reason: files the kubeconfig points at, and logins that run a
//! program (`exec`, `auth-provider`).

use std::sync::Arc;

use base64::Engine as _;
use rustls::client::danger::{HandshakeSignatureValid, ServerCertVerified, ServerCertVerifier};
use rustls::crypto::{verify_tls12_signature, verify_tls13_signature, CryptoProvider};
use rustls::pki_types::pem::PemObject;
use rustls::pki_types::{CertificateDer, PrivateKeyDer, ServerName, UnixTime};
use rustls::{ClientConfig, DigitallySignedStruct, RootCertStore, SignatureScheme};
use serde::de::IgnoredAny;
use serde::{Deserialize, Serialize};

#[derive(Deserialize, Default)]
#[serde(rename_all = "kebab-case")]
struct Kubeconfig {
    #[serde(default)]
    clusters: Option<Vec<NamedCluster>>,
    #[serde(default)]
    contexts: Option<Vec<NamedContext>>,
    #[serde(default)]
    users: Option<Vec<NamedUser>>,
    #[serde(default)]
    current_context: Option<String>,
}

#[derive(Deserialize)]
struct NamedCluster {
    name: String,
    #[serde(default)]
    cluster: Option<ClusterInfo>,
}

#[derive(Deserialize, Default)]
#[serde(rename_all = "kebab-case")]
struct ClusterInfo {
    #[serde(default)]
    server: Option<String>,
    #[serde(default)]
    certificate_authority_data: Option<String>,
    #[serde(default)]
    certificate_authority: Option<String>,
    #[serde(default)]
    insecure_skip_tls_verify: Option<bool>,
    #[serde(default)]
    tls_server_name: Option<String>,
}

#[derive(Deserialize)]
struct NamedContext {
    name: String,
    #[serde(default)]
    context: Option<ContextInfo>,
}

#[derive(Deserialize, Default)]
struct ContextInfo {
    #[serde(default)]
    cluster: String,
    #[serde(default)]
    user: Option<String>,
    #[serde(default)]
    namespace: Option<String>,
}

#[derive(Deserialize)]
struct NamedUser {
    name: String,
    #[serde(default)]
    user: Option<AuthInfo>,
}

#[derive(Deserialize, Default)]
#[serde(rename_all = "kebab-case")]
struct AuthInfo {
    #[serde(default)]
    token: Option<String>,
    #[serde(default)]
    token_file: Option<String>,
    #[serde(default)]
    client_certificate_data: Option<String>,
    #[serde(default)]
    client_key_data: Option<String>,
    #[serde(default)]
    client_certificate: Option<String>,
    #[serde(default)]
    client_key: Option<String>,
    #[serde(default)]
    username: Option<String>,
    #[serde(default)]
    password: Option<String>,
    #[serde(default)]
    exec: Option<IgnoredAny>,
    #[serde(default)]
    auth_provider: Option<IgnoredAny>,
}

/// One context of a kubeconfig, as its editor lists them (the app's `ContextInfo`).
#[derive(Serialize)]
#[serde(rename_all = "camelCase")]
pub struct ContextRow {
    pub name: String,
    pub cluster: String,
    pub server: String,
    pub namespace: Option<String>,
    pub user: String,
}

fn parse(yaml: &str) -> Result<Kubeconfig, String> {
    serde_saphyr::from_str(yaml).map_err(|e| format!("Not a kubeconfig: {e}"))
}

/// The contexts a kubeconfig offers, and which one it uses by default.
pub fn contexts(yaml: &str) -> Result<(Vec<ContextRow>, Option<String>), String> {
    let kc = parse(yaml)?;
    let clusters = kc.clusters.unwrap_or_default();
    let server = |name: &str| clusters.iter().find(|c| c.name == name).and_then(|c| c.cluster.as_ref()).and_then(|c| c.server.clone()).unwrap_or_default();
    let list = kc
        .contexts
        .unwrap_or_default()
        .into_iter()
        .filter_map(|c| {
            let ctx = c.context?;
            Some(ContextRow { server: server(&ctx.cluster), name: c.name, cluster: ctx.cluster, namespace: ctx.namespace, user: ctx.user.unwrap_or_default() })
        })
        .collect();
    Ok((list, kc.current_context))
}

pub enum Auth {
    None,
    Bearer(String),
    Basic(String),
}

impl Drop for Auth {
    fn drop(&mut self) {
        match self {
            Auth::Bearer(s) | Auth::Basic(s) => zeroize::Zeroize::zeroize(s),
            Auth::None => {}
        }
    }
}

/// Where the API server is and how to talk to it.
pub struct Resolved {
    pub server: String,
    pub host: String,
    pub port: u16,
    /// The server address's own path (a cluster behind a proxy), no `/` at the end.
    pub base: String,
    pub namespace: String,
    /// None: plain HTTP.
    pub tls: Option<(Arc<ClientConfig>, String)>,
    pub auth: Auth,
}

/// Where a context's API server is: host and port, for the route.
pub fn server_of(yaml: &str, context: &str) -> Result<(String, u16), String> {
    let kc = parse(yaml)?;
    let (cluster, _, _) = pick(&kc, context)?;
    let server = cluster.server.clone().filter(|s| !s.is_empty()).ok_or("Missing Kubernetes API server")?;
    let (_, host, port, _) = split_server(&server)?;
    Ok((host, port))
}

fn pick<'a>(kc: &'a Kubeconfig, context: &str) -> Result<(&'a ClusterInfo, Option<&'a AuthInfo>, Option<String>), String> {
    let ctx = kc.contexts.iter().flatten().find(|c| c.name == context).ok_or("Unknown Kubernetes context")?;
    let ctx = ctx.context.as_ref().ok_or("Empty Kubernetes context")?;
    let cluster = kc.clusters.iter().flatten().find(|c| c.name == ctx.cluster).ok_or("Unknown Kubernetes cluster")?;
    let cluster = cluster.cluster.as_ref().ok_or("Empty Kubernetes cluster")?;
    let user = match ctx.user.as_deref().filter(|u| !u.is_empty()) {
        Some(name) => Some(kc.users.iter().flatten().find(|u| u.name == name).ok_or("Unknown Kubernetes user")?.user.as_ref().ok_or("Empty Kubernetes user")?),
        None => None,
    };
    Ok((cluster, user, ctx.namespace.clone()))
}

/// `https://host:port/path` as (https, host, port, path).
fn split_server(server: &str) -> Result<(bool, String, u16, String), String> {
    let url = url::Url::parse(server).map_err(|_| format!("Not a server address: {server}"))?;
    let https = match url.scheme() {
        "https" => true,
        "http" => false,
        other => return Err(format!("{server}: {other} is not an API server address")),
    };
    let host = url.host_str().ok_or_else(|| format!("No host in {server}"))?.trim_matches(['[', ']']).to_string();
    let port = url.port_or_known_default().unwrap_or(if https { 443 } else { 80 });
    Ok((https, host, port, url.path().trim_end_matches('/').to_string()))
}

fn browser_cannot(what: &str) -> String {
    format!(
        "This kubeconfig {what}, which a browser cannot do. Embed the files with `kubectl config view --raw --flatten --minify` and save that as the cluster's kubeconfig, or use the Reacher CM app."
    )
}

fn base64_data(what: &str, data: &str) -> Result<Vec<u8>, String> {
    let clean: String = data.chars().filter(|c| !c.is_whitespace()).collect();
    base64::engine::general_purpose::STANDARD.decode(clean).map_err(|e| format!("The kubeconfig's {what} is not base64: {e}"))
}

/// Read a context: its server, CA, client certificate and login.
pub fn resolve(yaml: &str, context: &str) -> Result<Resolved, String> {
    let kc = parse(yaml)?;
    let (cluster, user, namespace) = pick(&kc, context)?;
    let server = cluster.server.clone().filter(|s| !s.is_empty()).ok_or("Missing Kubernetes API server")?;
    let (https, host, port, base) = split_server(&server)?;
    let user = user.map(|u| u as &AuthInfo);
    if let Some(u) = user {
        if u.exec.is_some() || u.auth_provider.is_some() {
            return Err(browser_cannot("logs in by running a program (exec or auth-provider)"));
        }
        if u.token_file.as_deref().is_some_and(|f| !f.is_empty()) && u.token.as_deref().is_none_or(str::is_empty) {
            return Err(browser_cannot("reads its token from a file"));
        }
        if u.client_certificate.as_deref().is_some_and(|f| !f.is_empty()) || u.client_key.as_deref().is_some_and(|f| !f.is_empty()) {
            return Err(browser_cannot("reads its client certificate from a file"));
        }
    }
    let auth = match user {
        Some(u) if u.token.as_deref().is_some_and(|t| !t.is_empty()) => Auth::Bearer(u.token.clone().unwrap_or_default()),
        Some(u) if u.username.as_deref().is_some_and(|n| !n.is_empty()) => {
            let pair = format!("{}:{}", u.username.as_deref().unwrap_or_default(), u.password.as_deref().unwrap_or_default());
            Auth::Basic(base64::engine::general_purpose::STANDARD.encode(pair))
        }
        _ => Auth::None,
    };
    let tls = if https {
        if cluster.certificate_authority.as_deref().is_some_and(|f| !f.is_empty()) && cluster.certificate_authority_data.is_none() {
            return Err(browser_cannot("reads the cluster's CA certificate from a file"));
        }
        let ca = match &cluster.certificate_authority_data {
            Some(data) => {
                let pem = base64_data("certificate-authority-data", data)?;
                CertificateDer::pem_slice_iter(&pem).collect::<Result<Vec<_>, _>>().map_err(|e| format!("The kubeconfig's CA certificate is not PEM: {e}"))?
            }
            None => Vec::new(),
        };
        let client = match user.and_then(|u| u.client_certificate_data.as_deref().zip(u.client_key_data.as_deref())) {
            Some((cert, key)) => {
                let cert = base64_data("client-certificate-data", cert)?;
                let key = base64_data("client-key-data", key)?;
                let chain = CertificateDer::pem_slice_iter(&cert).collect::<Result<Vec<_>, _>>().map_err(|e| format!("The client certificate is not PEM: {e}"))?;
                let key = PrivateKeyDer::from_pem_slice(&key).map_err(|e| format!("The client key is not a PEM private key: {e}"))?;
                Some((chain, key))
            }
            None => None,
        };
        let name = cluster.tls_server_name.clone().filter(|n| !n.is_empty()).unwrap_or_else(|| host.clone());
        let config = tls_config(ca, cluster.insecure_skip_tls_verify == Some(true), client)?;
        Some((Arc::new(config), name))
    } else {
        None
    };
    Ok(Resolved { server, host, port, base, namespace: namespace.filter(|n| !n.is_empty()).unwrap_or_else(|| "default".into()), tls, auth })
}

/// TLS as `kubectl` sets it up: the kubeconfig's CA alone when it names
/// one, else the public roots; no check at all when it says
/// `insecure-skip-tls-verify`.
fn tls_config(ca: Vec<CertificateDer<'static>>, insecure: bool, client: Option<crate::ftp::tls::ClientAuth>) -> Result<ClientConfig, String> {
    let provider = Arc::new(crate::tls::ring_provider());
    let builder = ClientConfig::builder_with_provider(provider.clone()).with_safe_default_protocol_versions().map_err(|e| format!("TLS setup failed: {e}"))?;
    let builder = if insecure {
        builder.dangerous().with_custom_certificate_verifier(Arc::new(NoCheck(provider)))
    } else {
        let mut roots = RootCertStore::empty();
        if ca.is_empty() {
            roots.extend(webpki_roots::TLS_SERVER_ROOTS.iter().cloned());
        } else {
            for c in ca {
                roots.add(c).map_err(|e| format!("The kubeconfig's CA certificate cannot be used: {e}"))?;
            }
        }
        builder.with_root_certificates(roots)
    };
    match client {
        Some((chain, key)) => builder.with_client_auth_cert(chain, key).map_err(|e| format!("The client certificate cannot be used: {e}")),
        None => Ok(builder.with_no_client_auth()),
    }
}

/// `insecure-skip-tls-verify: true`: any certificate (signatures still checked).
#[derive(Debug)]
struct NoCheck(Arc<CryptoProvider>);

impl ServerCertVerifier for NoCheck {
    fn verify_server_cert(&self, _: &CertificateDer<'_>, _: &[CertificateDer<'_>], _: &ServerName<'_>, _: &[u8], _: UnixTime) -> Result<ServerCertVerified, rustls::Error> {
        Ok(ServerCertVerified::assertion())
    }

    fn verify_tls12_signature(&self, message: &[u8], cert: &CertificateDer<'_>, dss: &DigitallySignedStruct) -> Result<HandshakeSignatureValid, rustls::Error> {
        verify_tls12_signature(message, cert, dss, &self.0.signature_verification_algorithms)
    }

    fn verify_tls13_signature(&self, message: &[u8], cert: &CertificateDer<'_>, dss: &DigitallySignedStruct) -> Result<HandshakeSignatureValid, rustls::Error> {
        verify_tls13_signature(message, cert, dss, &self.0.signature_verification_algorithms)
    }

    fn supported_verify_schemes(&self) -> Vec<SignatureScheme> {
        self.0.signature_verification_algorithms.supported_schemes()
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    const KC: &str = "apiVersion: v1
kind: Config
current-context: dev
clusters:
- name: c1
  cluster:
    server: https://k8s.example.com:6443/base/
    insecure-skip-tls-verify: true
- name: c2
  cluster:
    server: https://10.0.0.5
    certificate-authority: /etc/ca.crt
contexts:
- name: dev
  context: {cluster: c1, user: u1, namespace: apps}
- name: files
  context: {cluster: c2, user: u1}
- name: exec
  context: {cluster: c1, user: u2}
users:
- name: u1
  user: {token: abc}
- name: u2
  user:
    exec: {command: aws, apiVersion: client.authentication.k8s.io/v1}
";

    #[test]
    fn lists_contexts_with_their_servers() {
        let (list, current) = contexts(KC).unwrap();
        assert_eq!(current.as_deref(), Some("dev"));
        assert_eq!(list.len(), 3);
        assert_eq!(list[0].server, "https://k8s.example.com:6443/base/");
        assert_eq!(list[0].user, "u1");
    }

    #[test]
    fn finds_the_server_for_the_route() {
        assert_eq!(server_of(KC, "dev").unwrap(), ("k8s.example.com".to_string(), 6443));
        assert_eq!(server_of(KC, "files").unwrap(), ("10.0.0.5".to_string(), 443));
        assert!(server_of(KC, "nope").is_err());
    }

    #[test]
    fn reads_a_token_context() {
        let r = resolve(KC, "dev").unwrap();
        assert_eq!(r.base, "/base");
        assert_eq!(r.namespace, "apps");
        assert!(matches!(r.auth, Auth::Bearer(ref t) if t == "abc"));
        assert!(r.tls.is_some());
    }

    #[test]
    fn refuses_what_a_browser_cannot_do() {
        let e = resolve(KC, "exec").err().unwrap();
        assert!(e.contains("running a program"), "{e}");
        let e = resolve(KC, "files").err().unwrap();
        assert!(e.contains("CA certificate from a file"), "{e}");
    }
}
