use crate::http::SyncJson;
use std::collections::BTreeMap;
#[cfg(desktop)]
use std::net::Ipv4Addr;
#[cfg(desktop)]
use std::sync::Arc;
use std::time::{Duration, Instant};

#[cfg(desktop)]
use axum::{
    extract::State,
    http::{header, Uri},
    response::IntoResponse,
    routing::get,
    Router,
};
use base64::{engine::general_purpose::URL_SAFE_NO_PAD, Engine};
use reqwest::{Client, Response, StatusCode};
use serde::{Deserialize, Serialize};
#[cfg(any(desktop, mobile))]
use sha2::{Digest, Sha256};
use tauri_plugin_opener::OpenerExt;
use tokio::sync::{Mutex, Notify};
#[cfg(desktop)]
use tokio::{net::TcpListener, sync::oneshot};
use url::Url;
use zeroize::Zeroizing;

const CLIENT_ID: &str = "reachercm-desktop";
#[cfg(desktop)]
const TIMEOUT: Duration = Duration::from_secs(600);
type Result<T> = std::result::Result<T, &'static str>;
const SERVER_ERROR: &str = "sync_account.error_server";
const REVOKED: &str = "sync_account.error_revoked";
const KEYCHAIN_ERROR: &str = "sync_account.error_keychain";
const ACCOUNT_REQUEST_WAIT: Duration = Duration::from_secs(15);
#[cfg(desktop)]
const CALLBACK_ERROR: &str = "sync_account.error_callback";
const CANCELED: &str = "sync_account.canceled";

static ACTION: Mutex<()> = Mutex::const_new(());
static CANCEL: Notify = Notify::const_new();
static POLICY_CHECK: Mutex<Option<(String, Instant)>> = Mutex::const_new(None);
static ACCESS: Mutex<Option<CachedAccess>> = Mutex::const_new(None);

struct CachedAccess {
    server: Url,
    device_id: String,
    token: Zeroizing<String>,
    valid_until: Instant,
}

#[derive(Clone, Deserialize, PartialEq, Eq, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct AccountView {
    pub(crate) server: String,
    pub(crate) username: String,
    device_id: String,
}

#[derive(Deserialize, Serialize)]
struct StoredAccount {
    account: AccountView,
    refresh: String,
    #[serde(default)]
    retry_secret: Option<String>,
    // Keep the last refresh token for the read-only device policy service.
    #[serde(default)]
    needs_sign_in: bool,
}

#[derive(Deserialize)]
struct Tokens {
    access_token: String,
    refresh_token: String,
    device_id: String,
    expires_in: u64,
}

#[derive(Deserialize)]
struct Identity {
    username: String,
    device_id: String,
}

pub(crate) fn origin(input: &str) -> Result<Url> {
    const ERROR: &str = "sync_account.error_url";
    let url = Url::parse(input.trim()).map_err(|_| ERROR)?;
    let loopback = match url.host() {
        Some(url::Host::Ipv4(address)) => address.is_loopback(),
        Some(url::Host::Ipv6(address)) => address.is_loopback(),
        Some(url::Host::Domain(name)) => name == "localhost",
        None => false,
    };
    let allowed_scheme = url.scheme() == "https" || (url.scheme() == "http" && loopback);
    if !allowed_scheme
        || url.host().is_none()
        || !url.username().is_empty()
        || url.password().is_some()
        || url.path() != "/"
        || url.query().is_some()
        || url.fragment().is_some()
    {
        return Err(ERROR);
    }
    Ok(url)
}

fn endpoint(origin: &Url, path: &str) -> Url {
    let mut url = origin.clone();
    url.set_path(path);
    url
}

fn http(origin: &Url) -> Result<Client> {
    http_builder(origin).timeout(Duration::from_secs(12)).build().map_err(|_| SERVER_ERROR)
}

fn http_builder(origin: &Url) -> reqwest::ClientBuilder {
    let mut builder = crate::http::client_builder()
        .redirect(reqwest::redirect::Policy::none());
    if origin.scheme() == "http" {
        builder = builder.no_proxy();
    }
    builder
}

#[cfg(any(not(target_os = "android"), test))]
fn entry() -> Result<keyring_core::Entry> {
    crate::vault::manager::keychain_entry_in("reachercm-sync-account", "desktop")
        .map_err(|_| KEYCHAIN_ERROR)
}

#[cfg(any(not(target_os = "android"), test))]
fn saved() -> Result<Option<StoredAccount>> {
    match entry()?.get_password() {
        Ok(secret) => serde_json::from_str(&Zeroizing::new(secret))
            .map(Some)
            .map_err(|_| KEYCHAIN_ERROR),
        Err(keyring_core::Error::NoEntry) => Ok(None),
        Err(_) => Err(KEYCHAIN_ERROR),
    }
}

#[cfg(any(not(target_os = "android"), test))]
fn save(account: &StoredAccount) -> Result<()> {
    let secret = Zeroizing::new(serde_json::to_string(account).map_err(|_| KEYCHAIN_ERROR)?);
    entry()?.set_password(&secret).map_err(|_| KEYCHAIN_ERROR)
}

#[cfg(any(not(target_os = "android"), test))]
fn forget() -> Result<()> {
    match entry()?.delete_credential() {
        Ok(()) | Err(keyring_core::Error::NoEntry) => Ok(()),
        Err(_) => Err(KEYCHAIN_ERROR),
    }
}

#[cfg(all(target_os = "android", not(test)))]
const ACCOUNT_KEY: &str = "sync-account";

#[cfg(all(target_os = "android", not(test)))]
fn saved() -> Result<Option<StoredAccount>> {
    use crate::vault::{manager::android_keychain, VaultError};
    match android_keychain::get(ACCOUNT_KEY) {
        Ok(secret) => serde_json::from_slice(&Zeroizing::new(secret))
            .map(Some)
            .map_err(|_| KEYCHAIN_ERROR),
        Err(VaultError::KeychainKeyMissing) => Ok(None),
        Err(_) => Err(KEYCHAIN_ERROR),
    }
}

#[cfg(all(target_os = "android", not(test)))]
fn save(account: &StoredAccount) -> Result<()> {
    use crate::vault::manager::android_keychain;
    let secret = Zeroizing::new(serde_json::to_vec(account).map_err(|_| KEYCHAIN_ERROR)?);
    android_keychain::store(ACCOUNT_KEY, &secret).map_err(|_| KEYCHAIN_ERROR)
}

#[cfg(all(target_os = "android", not(test)))]
fn forget() -> Result<()> {
    crate::vault::manager::android_keychain::delete(ACCOUNT_KEY).map_err(|_| KEYCHAIN_ERROR)
}

#[cfg(any(desktop, mobile, test))]
fn random_token() -> String {
    URL_SAFE_NO_PAD.encode(rand::random::<[u8; 32]>())
}

fn valid_token(value: &str) -> bool {
    value.len() == 43
        && URL_SAFE_NO_PAD
            .decode(value)
            .is_ok_and(|bytes| bytes.len() == 32)
}

#[cfg(any(desktop, test))]
type CallbackResult = Result<String>;

#[cfg(desktop)]
struct Callback {
    state: String,
    code: Mutex<Option<oneshot::Sender<CallbackResult>>>,
}

#[cfg(desktop)]
async fn receive_callback(State(flow): State<Arc<Callback>>, uri: Uri) -> impl IntoResponse {
    let result = callback_code(uri.query().unwrap_or_default(), &flow.state);
    let (status, message) = match result {
        Some(result) => match flow.code.lock().await.take() {
            Some(sender) => {
                let text = if result.is_ok() {
                    "Approval received. Return to Reacher CM to finish signing in."
                } else {
                    "Sign-in canceled. You can return to Reacher CM."
                };
                let _ = sender.send(result);
                (StatusCode::OK, text)
            }
            None => (StatusCode::GONE, "This sign-in request has ended."),
        },
        None => (StatusCode::BAD_REQUEST, "This sign-in response is invalid."),
    };
    (
        status,
        [
            (header::CACHE_CONTROL, "no-store"),
            (header::REFERRER_POLICY, "no-referrer"),
        ],
        message,
    )
}

#[cfg(any(desktop, test))]
fn callback_code(query: &str, expected_state: &str) -> Option<CallbackResult> {
    let (mut state, mut code, mut error) = (None, None, None);
    for (name, value) in url::form_urlencoded::parse(query.as_bytes()) {
        let field = match name.as_ref() {
            "state" => &mut state,
            "code" => &mut code,
            "error" => &mut error,
            _ => continue,
        };
        if field.replace(value).is_some() {
            return None;
        }
    }
    if state.as_deref() != Some(expected_state) {
        return None;
    }
    match (code, error) {
        (Some(code), None) if valid_token(&code) => Some(Ok(code.into_owned())),
        (None, Some(error)) if error == "access_denied" => Some(Err(CANCELED)),
        _ => None,
    }
}

async fn post_form(
    client: &Client,
    origin: &Url,
    path: &str,
    fields: &[(&str, &str)],
) -> Result<Response> {
    let body = url::form_urlencoded::Serializer::new(String::new())
        .extend_pairs(fields.iter().copied())
        .finish();
    client
        .post(endpoint(origin, path))
        .header(reqwest::header::CONTENT_TYPE, "application/x-www-form-urlencoded")
        .body(body)
        .send()
        .await
        .map_err(|_| SERVER_ERROR)
}

async fn tokens(client: &Client, origin: &Url, fields: &[(&str, &str)]) -> Result<Tokens> {
    let response = post_form(client, origin, "/oauth/token", fields).await?;
    if response.status() == StatusCode::BAD_REQUEST {
        let body = response
            .sync_json::<serde_json::Value>()
            .await
            .map_err(|_| SERVER_ERROR)?;
        return Err(if body["error"] == "invalid_grant" {
            REVOKED
        } else {
            SERVER_ERROR
        });
    }
    parse_tokens(response).await
}

async fn parse_tokens(response: Response) -> Result<Tokens> {
    let value = response
        .error_for_status()
        .map_err(|_| SERVER_ERROR)?
        .sync_json::<Tokens>()
        .await
        .map_err(|_| SERVER_ERROR)?;
    if !valid_token(&value.access_token)
        || !valid_token(&value.refresh_token)
        || !valid_token(&value.device_id)
    {
        return Err(SERVER_ERROR);
    }
    Ok(value)
}

async fn identity(client: &Client, server: &Url, tokens: &Tokens) -> Result<Identity> {
    let response = client
        .get(endpoint(server, "/api/v1/me"))
        .bearer_auth(&tokens.access_token)
        .send()
        .await
        .map_err(|_| SERVER_ERROR)?;
    if response.status() == StatusCode::UNAUTHORIZED {
        return Err(REVOKED);
    }
    let identity = response
        .error_for_status()
        .map_err(|_| SERVER_ERROR)?
        .sync_json::<Identity>()
        .await
        .map_err(|_| SERVER_ERROR)?;
    if identity.device_id != tokens.device_id || identity.username.is_empty() {
        return Err(SERVER_ERROR);
    }
    Ok(identity)
}

async fn revoke(client: &Client, server: &Url, refresh: &str) -> bool {
    post_form(
        client,
        server,
        "/oauth/revoke",
        &[("client_id", CLIENT_ID), ("token", refresh)],
    )
    .await
    .is_ok_and(|response| response.status().is_success())
}

#[cfg(desktop)]
async fn browser_code(server: &Url, label: &str, verifier: &str) -> Result<(String, String)> {
    let cancel = CANCEL.notified();
    tokio::pin!(cancel);
    cancel.as_mut().enable();
    let listener = TcpListener::bind((Ipv4Addr::LOCALHOST, 0))
        .await
        .map_err(|_| CALLBACK_ERROR)?;
    let address = listener.local_addr().map_err(|_| CALLBACK_ERROR)?;
    let redirect = format!("http://{address}/oauth/callback");
    let state = random_token();
    let challenge = URL_SAFE_NO_PAD.encode(Sha256::digest(verifier.as_bytes()));
    let platform = match std::env::consts::OS {
        "macos" => "macOS",
        "windows" => "Windows",
        _ => "Linux",
    };
    let mut authorization = endpoint(server, "/oauth/authorize");
    authorization.query_pairs_mut().extend_pairs([
        ("client_id", CLIENT_ID),
        ("response_type", "code"),
        ("redirect_uri", redirect.as_str()),
        ("state", state.as_str()),
        ("code_challenge_method", "S256"),
        ("code_challenge", challenge.as_str()),
        ("device_name", label),
        ("platform", platform),
    ]);
    let (send_code, receive_code) = oneshot::channel();
    let (shutdown, stopped) = oneshot::channel();
    let router = Router::new()
        .route("/oauth/callback", get(receive_callback))
        .with_state(Arc::new(Callback {
            state,
            code: Mutex::new(Some(send_code)),
        }));
    tokio::spawn(async move {
        let server = axum::serve(listener, router).with_graceful_shutdown(async {
            let _ = stopped.await;
        });
        let _ = tokio::time::timeout(TIMEOUT + Duration::from_secs(5), server).await;
    });
    // Dropping shutdown also stops the listener if opening the browser fails.
    tauri_plugin_opener::open_url(authorization.as_str(), None::<&str>)
        .map_err(|_| "sync_account.error_browser")?;
    let result = tokio::select! {
        _ = &mut cancel => Err(CANCELED),
        result = tokio::time::timeout(TIMEOUT, receive_code) =>
            result.map_err(|_| "sync_account.error_expired")?.map_err(|_| CALLBACK_ERROR)?,
    };
    let _ = shutdown.send(());
    Ok((result?, redirect))
}

pub(crate) fn account_status() -> Result<Option<AccountView>> {
    Ok(saved()?.filter(|account| !account.needs_sign_in).map(|account| account.account))
}

#[tauri::command]
pub async fn sync_account_status() -> Result<Option<AccountView>> {
    account_status()
}

#[cfg(desktop)]
#[tauri::command]
pub async fn sync_account_sign_in(server: String, label: String) -> Result<AccountView> {
    let _action = ACTION.try_lock().map_err(|_| "sync_account.busy")?;
    if account_status()?.is_some() {
        return Err("sync_account.error_existing");
    }
    let server = origin(&server)?;
    let http = http(&server)?;
    let label = label.trim();
    if label.is_empty() || label.chars().count() > 64 || label.chars().any(char::is_control) {
        return Err("sync_account.error_label");
    }
    let verifier = Zeroizing::new(random_token());
    let (code, redirect) = browser_code(&server, label, &verifier).await?;
    let code = Zeroizing::new(code);
    let value = tokens(
        &http,
        &server,
        &[
            ("client_id", CLIENT_ID),
            ("grant_type", "authorization_code"),
            ("code", &code),
            ("redirect_uri", &redirect),
            ("code_verifier", &verifier),
        ],
    )
    .await?;
    install_account(&http, &server, value).await
}

/// App-initiated mobile sign-in. The portal approves the request in the
/// system browser and the phone resumes polling when brought to the foreground.
#[cfg(mobile)]
#[tauri::command]
pub async fn sync_account_mobile_sign_in(
    app: tauri::AppHandle,
    server: String,
    label: String,
) -> Result<AccountView> {
    let _action = ACTION.try_lock().map_err(|_| "sync_account.busy")?;
    if account_status()?.is_some() {
        return Err("sync_account.error_existing");
    }
    let server = origin(&server)?;
    let http = http(&server)?;
    let label = label.trim();
    if label.is_empty() || label.chars().count() > 64 || label.chars().any(char::is_control) {
        return Err("sync_account.error_label");
    }
    let platform = if cfg!(target_os = "ios") { "iOS" } else { "Android" };
    let state = random_token();
    let verifier = Zeroizing::new(random_token());
    let challenge = URL_SAFE_NO_PAD.encode(Sha256::digest(verifier.as_bytes()));
    let mut authorization = endpoint(&server, "/oauth/authorize");
    authorization.query_pairs_mut().extend_pairs([
        ("client_id", "reachercm-mobile"),
        ("response_type", "code"),
        ("redirect_uri", "urn:reachercm:mobile"),
        ("state", state.as_str()),
        ("code_challenge", challenge.as_str()),
        ("code_challenge_method", "S256"),
        ("device_name", label),
        ("platform", platform),
    ]);
    let cancel = CANCEL.notified();
    tokio::pin!(cancel);
    cancel.as_mut().enable();
    app.opener()
        .open_url(authorization.as_str(), None::<&str>)
        .map_err(|_| "sync_account.error_browser")?;

    let fields = [("state", state.as_str()), ("code_verifier", verifier.as_str())];
    let started = Instant::now();
    loop {
        tokio::select! {
            _ = &mut cancel => return Err(CANCELED),
            _ = tokio::time::sleep(Duration::from_secs(2)) => {}
        }
        if started.elapsed() >= Duration::from_secs(600) {
            return Err("sync_account.error_expired");
        }
        let response = tokio::select! {
            _ = &mut cancel => return Err(CANCELED),
            response = post_form(&http, &server, "/oauth/mobile/redeem", &fields) => response?,
        };
        match response.status() {
            StatusCode::ACCEPTED => continue,
            StatusCode::OK => return install_account(&http, &server, parse_tokens(response).await?).await,
            StatusCode::FORBIDDEN => return Err(CANCELED),
            StatusCode::NOT_FOUND => return Err("sync_account.mobile_browser_upgrade"),
            _ => return Err(SERVER_ERROR),
        }
    }
}

async fn install_account(http: &Client, server: &Url, value: Tokens) -> Result<AccountView> {
    let identity = match identity(http, server, &value).await {
        Ok(identity) => identity,
        Err(err) => {
            revoke(http, server, &value.refresh_token).await;
            return Err(err);
        }
    };
    let account = AccountView {
        server: server.to_string(),
        username: identity.username,
        device_id: identity.device_id,
    };
    let stored = StoredAccount {
        account: account.clone(),
        refresh: value.refresh_token.clone(),
        retry_secret: None,
        needs_sign_in: false,
    };
    if let Err(err) = save(&stored) {
        revoke(http, server, &stored.refresh).await;
        return Err(err);
    }
    remember_access(server, value).await;
    crate::vault::manager::request_sync();
    Ok(account)
}

#[cfg(any(mobile, test))]
fn parse_pairing(code: &str) -> Result<(Url, &str)> {
    const ERROR: &str = "sync_account.pair_invalid";
    let (server, secret) = code
        .trim()
        .strip_prefix("reachercm-pair1:")
        .and_then(|value| value.split_once('#'))
        .ok_or(ERROR)?;
    if !valid_token(secret) {
        return Err(ERROR);
    }
    Ok((origin(server)?, secret))
}

#[cfg(any(mobile, test))]
#[tauri::command]
pub fn sync_account_pair_origin(code: String) -> Result<String> {
    let code = Zeroizing::new(code);
    parse_pairing(&code).map(|(server, _)| server.to_string())
}

#[cfg(any(mobile, test))]
#[tauri::command]
pub async fn sync_account_pair(
    code: String,
    label: String,
    verification: tauri::ipc::Channel<String>,
) -> Result<AccountView> {
    let _action = ACTION.try_lock().map_err(|_| "sync_account.busy")?;
    if account_status()?.is_some() {
        return Err("sync_account.error_existing");
    }
    let code = Zeroizing::new(code);
    let (server, secret) = parse_pairing(&code)?;
    let client = http(&server)?;
    let label = label.trim();
    if label.is_empty() || label.chars().count() > 64 || label.chars().any(char::is_control) {
        return Err("sync_account.error_label");
    }
    let platform = if cfg!(target_os = "ios") {
        "iOS"
    } else {
        "Android"
    };
    let tokens = pair_device(&client, &server, secret, label, platform, |code| {
        verification.send(code).map_err(|_| CANCELED)
    })
    .await?;
    install_account(&client, &server, tokens).await
}

#[cfg(any(mobile, test))]
async fn pair_device(
    client: &Client,
    server: &Url,
    secret: &str,
    label: &str,
    platform: &str,
    verification: impl FnOnce(String) -> Result<()>,
) -> Result<Tokens> {
    let proof = Zeroizing::new(random_token());
    let cancel = CANCEL.notified();
    tokio::pin!(cancel);
    cancel.as_mut().enable();
    let started = Instant::now();
    let fields = [("secret", secret), ("proof", proof.as_str())];
    let claim = [
        fields[0],
        fields[1],
        ("device_name", label),
        ("platform", platform),
    ];
    let response = tokio::select! {
        _ = &mut cancel => return Err(CANCELED),
        response = post_form(client, server, "/api/v1/device-pairing/claim", &claim) => response?,
    };
    match response.status() {
        StatusCode::OK => {}
        StatusCode::GONE => return Err("sync_account.error_expired"),
        _ => return Err(SERVER_ERROR),
    }
    #[derive(Deserialize)]
    struct Claim {
        code: String,
    }
    let claim = response.sync_json::<Claim>().await.map_err(|_| SERVER_ERROR)?;
    if claim.code.len() != 6 || !claim.code.bytes().all(|b| b.is_ascii_digit()) {
        return Err(SERVER_ERROR);
    }
    verification(claim.code)?;
    loop {
        tokio::select! {
            _ = &mut cancel => return Err(CANCELED),
            _ = tokio::time::sleep(Duration::from_secs(3)) => {}
        }
        if started.elapsed() >= Duration::from_secs(300) {
            return Err("sync_account.error_expired");
        }
        let response = post_form(client, server, "/api/v1/device-pairing/redeem", &fields).await?;
        match response.status() {
            StatusCode::ACCEPTED => continue,
            StatusCode::OK => return parse_tokens(response).await,
            StatusCode::GONE => return Err("sync_account.error_expired"),
            _ => return Err(SERVER_ERROR),
        }
    }
}

#[tauri::command]
pub fn sync_account_cancel() {
    CANCEL.notify_waiters();
}

#[tauri::command]
pub async fn sync_account_check() -> Result<AccountView> {
    let _action = ACTION.try_lock().map_err(|_| "sync_account.busy")?;
    let mut stored = saved()?.filter(|stored| !stored.needs_sign_in).ok_or(REVOKED)?;
    let server = origin(&stored.account.server)?;
    let http = http(&server)?;
    let fresh = refresh_access(&http, &server, &mut stored).await?;
    match identity(&http, &server, &fresh).await {
        Ok(identity) if identity.username == stored.account.username => {
            remember_access(&server, fresh).await;
            Ok(stored.account)
        }
        Err(REVOKED) => {
            require_sign_in(&mut stored).await?;
            Err(REVOKED)
        }
        Err(error) => Err(error),
        Ok(_) => Err(SERVER_ERROR),
    }
}

#[tauri::command]
pub async fn sync_account_sign_out() -> Result<bool> {
    let _action = ACTION.try_lock().map_err(|_| "sync_account.busy")?;
    let Some(stored) = saved()? else {
        return Ok(true);
    };
    clear_account().await?;
    let Ok(server) = origin(&stored.account.server) else {
        return Ok(false);
    };
    let Ok(http) = http(&server) else {
        return Ok(false);
    };
    if let Some(retry) = &stored.retry_secret {
        // A refresh might already have committed before sign-out. Recover
        // the active credential so revocation reaches the right token.
        return match tokens(&http, &server, &[
            ("client_id", CLIENT_ID), ("grant_type", "refresh_token"),
            ("refresh_token", &stored.refresh), ("retry_secret", retry),
        ]).await {
            Ok(fresh) => Ok(revoke(&http, &server, &fresh.refresh_token).await),
            Err(REVOKED) => Ok(true),
            Err(_) => Ok(false),
        };
    }
    Ok(revoke(&http, &server, &stored.refresh).await)
}

#[tauri::command]
pub async fn sync_account_manage(app: tauri::AppHandle, organizations: Option<bool>) -> Result<()> {
    let stored = saved()?.ok_or(REVOKED)?;
    let server = origin(&stored.account.server)?;
    let path = if organizations == Some(true) {
        "/organizations"
    } else {
        "/devices"
    };
    app.opener().open_url(endpoint(&server, path).as_str(), None::<&str>)
        .map_err(|_| "sync_account.error_browser")
}

async fn clear_account() -> Result<()> {
    *ACCESS.lock().await = None;
    forget()
}

async fn require_sign_in(stored: &mut StoredAccount) -> Result<()> {
    *ACCESS.lock().await = None;
    stored.needs_sign_in = true;
    save(stored)
}

#[derive(Clone, Copy, Debug, Deserialize, PartialEq, Eq)]
#[serde(rename_all = "snake_case")]
pub(crate) enum DeviceVaultState {
    Active,
    Suspended,
    Revoked,
}

#[derive(Deserialize)]
pub(crate) struct ManagedVaultRemoval {
    pub(crate) organization_id: uuid::Uuid,
    pub(crate) vault_id: uuid::Uuid,
    pub(crate) grant_id: uuid::Uuid,
}

#[derive(Deserialize)]
pub(crate) struct DeviceVaultPolicy {
    version: u8,
    device_id: String,
    username: String,
    pub(crate) state: DeviceVaultState,
    pub(crate) removals: Vec<ManagedVaultRemoval>,
}

impl DeviceVaultPolicy {
    fn matches(&self, account: &AccountView) -> bool {
        self.version == 1 && self.device_id == account.device_id && self.username == account.username
    }
}

/// Only this authenticated response can authorize managed actions. Older
/// servers, invalid tokens, timeouts and invalid responses leave policy unchanged.
pub(crate) async fn managed_vault_policy(force: bool) -> Option<(AccountView, DeviceVaultPolicy)> {
    let stored = saved().ok()??;
    let mut checked = POLICY_CHECK.lock().await;
    if !force && checked.as_ref().is_some_and(|(device, time)| {
        device == &stored.account.device_id && time.elapsed() < Duration::from_secs(15)
    }) {
        return None;
    }
    *checked = Some((stored.account.device_id.clone(), Instant::now()));
    drop(checked);
    let server = origin(&stored.account.server).ok()?;
    let http = http(&server).ok()?;
    let mut response = http
        .get(endpoint(&server, "/api/v1/device-vault-policy"))
        .timeout(Duration::from_secs(3))
        .bearer_auth(&stored.refresh)
        .send()
        .await
        .ok()?;
    if response.status() != StatusCode::OK {
        return None;
    }
    let mut body = Vec::new();
    while let Some(part) = response.chunk().await.ok()? {
        if body.len() + part.len() > 512 * 1024 {
            return None;
        }
        body.extend_from_slice(&part);
    }
    let policy = serde_json::from_slice::<DeviceVaultPolicy>(&body).ok()?;
    if !policy.matches(&stored.account) {
        return None;
    }
    let current = saved().ok()??;
    if current.account.device_id != stored.account.device_id || current.refresh != stored.refresh {
        return None;
    }
    // A policy read never holds the account lock across the network. Only
    // update the saved sign-in state if this is still the same credential.
    if policy.state != DeviceVaultState::Active && !current.needs_sign_in {
        if let Ok(_action) = ACTION.try_lock() {
            if let Ok(Some(mut current)) = saved() {
                if current.account.device_id == stored.account.device_id && current.refresh == stored.refresh {
                    let _ = require_sign_in(&mut current).await;
                }
            }
        }
    }
    Some((stored.account, policy))
}

#[tauri::command]
pub async fn sync_account_managed_removal(
    enabled: Option<bool>,
    state: tauri::State<'_, crate::state::AppState>,
) -> std::result::Result<bool, String> {
    let account = account_status()?.ok_or(REVOKED)?;
    let mut manager = state.vault_manager.lock().await;
    if let Some(enabled) = enabled {
        manager.set_managed_removal(&account, enabled).await.map_err(|e| e.to_string())?;
        crate::vault::manager::request_sync();
    }
    Ok(manager.managed_removal_enabled(&account))
}

async fn refresh_access(
    client: &Client,
    server: &Url,
    stored: &mut StoredAccount,
) -> Result<Tokens> {
    // Persist the operation secret before sending a rotating refresh. An
    // interrupted request can then recover the same successor after restart.
    if stored.retry_secret.is_none() {
        stored.retry_secret = Some(random_token());
        save(stored)?;
    }
    let fresh = match tokens(
        client,
        server,
        &[
            ("client_id", CLIENT_ID),
            ("grant_type", "refresh_token"),
            ("refresh_token", &stored.refresh),
            ("retry_secret", stored.retry_secret.as_deref().unwrap_or_default()),
        ],
    )
    .await
    {
        Ok(tokens) => tokens,
        Err(REVOKED) => {
            require_sign_in(stored).await?;
            return Err(REVOKED);
        }
        Err(err) => return Err(err),
    };
    if fresh.device_id != stored.account.device_id {
        return Err(SERVER_ERROR);
    }
    stored.refresh.clone_from(&fresh.refresh_token);
    stored.retry_secret = None;
    save(stored)?;
    Ok(fresh)
}

async fn remember_access(server: &Url, value: Tokens) -> Zeroizing<String> {
    let token = Zeroizing::new(value.access_token);
    // Refresh a short time before expiry so a request has time to reach the server.
    let valid_until =
        Instant::now() + Duration::from_secs(value.expires_in.min(900).saturating_sub(30));
    *ACCESS.lock().await = Some(CachedAccess {
        server: server.clone(),
        device_id: value.device_id,
        token: token.clone(),
        valid_until,
    });
    token
}

#[derive(Deserialize, Serialize)]
pub struct PreferencePatch {
    revision: u64,
    changes: BTreeMap<String, String>,
}

#[derive(Deserialize, Serialize)]
pub struct PreferenceSnapshot {
    revision: u64,
    values: BTreeMap<String, String>,
    #[serde(skip_serializing_if = "Option::is_none")]
    supported: Option<Vec<String>>,
    #[serde(skip_deserializing)]
    conflict: bool,
}

#[tauri::command]
pub async fn sync_account_preferences(
    device_id: String,
    patch: Option<PreferencePatch>,
) -> Result<PreferenceSnapshot> {
    let response = account_request(
        |account| account.device_id == device_id,
        |http, server| {
            let url = endpoint(server, "/api/v1/preferences");
            match &patch {
                Some(patch) => http.patch(url).json(patch),
                None => http.get(url),
            }
        },
    )
    .await?;
    let status = response.status();
    if status != StatusCode::OK && status != StatusCode::CONFLICT {
        return Err(SERVER_ERROR);
    }
    let mut snapshot = response
        .sync_json::<PreferenceSnapshot>()
        .await
        .map_err(|_| SERVER_ERROR)?;
    snapshot.conflict = status == StatusCode::CONFLICT;
    Ok(snapshot)
}

/// The running sync server build and the features it serves, from
/// `GET /api/v1/me`. Servers before this existed send no `server` field.
#[derive(Clone, Debug, Default, Deserialize, Serialize, PartialEq, Eq)]
pub struct ServerInfo {
    #[serde(default)]
    version: String,
    #[serde(default)]
    commit: String,
    #[serde(default)]
    features: Vec<String>,
}

#[derive(Deserialize)]
struct ServerIdentity {
    #[serde(default)]
    server: Option<ServerInfo>,
}

/// What the signed-in sync server says about itself; `None` means a server
/// too old to say, so the app treats every newer feature as missing.
#[tauri::command]
pub async fn sync_account_server(device_id: String) -> Result<Option<ServerInfo>> {
    let response = account_request(
        |account| account.device_id == device_id,
        |http, server| http.get(endpoint(server, "/api/v1/me")),
    )
    .await?;
    if response.status() != StatusCode::OK {
        return Err(SERVER_ERROR);
    }
    let identity = response
        .sync_json::<ServerIdentity>()
        .await
        .map_err(|_| SERVER_ERROR)?;
    Ok(identity.server.map(|mut info| {
        // Display text only: keep it short and printable.
        for text in [&mut info.version, &mut info.commit] {
            text.retain(|c| !c.is_control());
            text.truncate(text.char_indices().nth(64).map_or(text.len(), |(i, _)| i));
        }
        info.features.retain(|f| f.len() <= 64);
        info.features.truncate(256);
        info
    }))
}

#[derive(Deserialize, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct DevicePreferenceReport {
    sync_enabled: bool,
    share_local_values: bool,
    modes: BTreeMap<String, String>,
    local_values: BTreeMap<String, String>,
}

#[tauri::command]
pub async fn sync_account_report_preferences(
    device_id: String,
    report: DevicePreferenceReport,
) -> Result<()> {
    let response = account_request(
        |account| account.device_id == device_id,
        |http, server| {
            http.put(endpoint(server, "/api/v1/device/preferences"))
                .json(&report)
        },
    )
    .await?;
    match response.status() {
        StatusCode::NO_CONTENT | StatusCode::NOT_FOUND | StatusCode::METHOD_NOT_ALLOWED => Ok(()),
        _ => Err(SERVER_ERROR),
    }
}

pub(crate) async fn vault_request(
    server: &Url,
    username: &str,
    request: impl Fn(&Client) -> reqwest::RequestBuilder,
) -> Result<Response> {
    account_request(
        |account| account.username == username && account.server == server.as_str(),
        |http, _| request(http),
    )
    .await
}

pub(crate) async fn supports_event_stream(account: &AccountView) -> Result<bool> {
    Ok(sync_account_server(account.device_id.clone()).await?
        .is_some_and(|server| server.features.iter().any(|feature| feature == "sync_events")))
}

/// Serialize credential refresh with other account operations, then release
/// the lock before waiting for a potentially buffered event-stream response.
pub(crate) async fn event_stream(account: &AccountView) -> Result<Response> {
    let server = origin(&account.server)?;
    let access = {
        let _action = lock_account_request().await?;
        let mut stored = saved()?.filter(|stored| !stored.needs_sign_in && stored.account == *account).ok_or(REVOKED)?;
        access_for(&http(&server)?, &server, &mut stored).await?
    };
    let streaming = http_builder(&server)
        .connect_timeout(Duration::from_secs(8))
        .read_timeout(Duration::from_secs(45))
        .build().map_err(|_| SERVER_ERROR)?;
    let response = tokio::time::timeout(
        Duration::from_secs(12),
        streaming.get(endpoint(&server, "/api/v1/events"))
            .header(reqwest::header::ACCEPT, "text/event-stream")
            .bearer_auth(access.as_str())
            .send(),
    ).await.map_err(|_| SERVER_ERROR)?.map_err(|_| SERVER_ERROR)?;
    if response.status() == StatusCode::UNAUTHORIZED {
        // Proxies can enforce their own authentication on this route. Let the
        // normal identity route verify or refresh the credentials before
        // interpreting this as an account failure.
        sync_account_server(account.device_id.clone()).await?;
    }
    Ok(response)
}

async fn lock_account_request() -> Result<tokio::sync::MutexGuard<'static, ()>> {
    tokio::time::timeout(ACCOUNT_REQUEST_WAIT, ACTION.lock())
        .await
        .map_err(|_| "sync_account.busy")
}

async fn access_for(http: &Client, server: &Url, stored: &mut StoredAccount) -> Result<Zeroizing<String>> {
    let cached = ACCESS
        .lock()
        .await
        .as_ref()
        .filter(|entry| {
            &entry.server == server
                && entry.device_id == stored.account.device_id
                && entry.valid_until > Instant::now()
        })
        .map(|entry| entry.token.clone());
    match cached {
        Some(token) => Ok(token),
        None => Ok(remember_access(server, refresh_access(http, server, stored).await?).await),
    }
}

async fn account_request(
    matches: impl Fn(&AccountView) -> bool,
    request: impl Fn(&Client, &Url) -> reqwest::RequestBuilder,
) -> Result<Response> {
    // Preference reporting, preference sync and vault sync can overlap. Only
    // getting or refreshing the access token takes turns, so refresh-token
    // rotation stays serialized while a slow vault transfer runs unlocked and
    // does not leave the other requests waiting until they report "busy".
    let first;
    let (server, http, mut access) = {
        let _action = lock_account_request().await?;
        let mut stored = account_for(&matches)?;
        let server = origin(&stored.account.server)?;
        let http = http(&server)?;
        let access = access_for(&http, &server, &mut stored).await?;
        first = stored.account;
        (server, http, access)
    };
    // The account can change while a request is in flight. A retry goes to the
    // first server, so it must never use another account's credentials.
    let matches = |account: &AccountView| {
        account.server == first.server && account.username == first.username && matches(account)
    };
    for attempt in 0..2 {
        let response = request(&http, &server)
            .bearer_auth(access.as_str())
            .send()
            .await
            .map_err(|_| SERVER_ERROR)?;
        if response.status() != StatusCode::UNAUTHORIZED {
            return Ok(response);
        }
        let _action = lock_account_request().await?;
        let mut stored = account_for(matches)?;
        if attempt == 0 {
            // Another request may have refreshed while this one was in flight.
            let fresh = access_for(&http, &server, &mut stored).await?;
            access = if *fresh != *access {
                fresh
            } else {
                remember_access(&server, refresh_access(&http, &server, &mut stored).await?).await
            };
            continue;
        }
        require_sign_in(&mut stored).await?;
        return Err(REVOKED);
    }
    Err(SERVER_ERROR)
}

fn account_for(matches: impl Fn(&AccountView) -> bool) -> Result<StoredAccount> {
    let stored = saved()?.filter(|stored| !stored.needs_sign_in).ok_or(REVOKED)?;
    if !matches(&stored.account) {
        return Err(REVOKED);
    }
    Ok(stored)
}

#[cfg(test)]
pub(crate) static VAULT_TEST_ACCOUNT: Mutex<()> = Mutex::const_new(());

#[cfg(test)]
pub(crate) async fn seed_vault_test_account(server: &str, username: &str) -> AccountView {
    seed_vault_test_tokens(
        server,
        username,
        random_token(),
        random_token(),
        random_token(),
    )
    .await
}

#[cfg(test)]
pub(crate) async fn seed_vault_test_tokens(
    server: &str,
    username: &str,
    access_token: String,
    refresh_token: String,
    device_id: String,
) -> AccountView {
    let _ = crate::tls::ring_provider().install_default();
    let server = origin(server).unwrap();
    let account = AccountView {
        server: server.to_string(),
        username: username.into(),
        device_id: device_id.clone(),
    };
    save(&StoredAccount {
        account: account.clone(),
        refresh: refresh_token.clone(),
        retry_secret: None,
        needs_sign_in: false,
    })
    .unwrap();
    remember_access(
        &server,
        Tokens {
            access_token,
            refresh_token,
            device_id,
            expires_in: 900,
        },
    )
    .await;
    account
}

#[cfg(test)]
pub(crate) async fn clear_vault_test_account() {
    clear_account().await.unwrap();
}

#[cfg(test)]
#[path = "sync_account_tls_tests.rs"]
mod tls_tests;

#[cfg(test)]
mod tests {
    use super::*;

    #[cfg(desktop)]
    #[tokio::test]
    async fn refresh_retry_survives_reloading_the_account() {
        let _account = VAULT_TEST_ACCOUNT.lock().await;
        let (sender, mut requests) = tokio::sync::mpsc::channel(2);
        let router = Router::new().route("/oauth/token", axum::routing::post(move |body: String| {
            let sender = sender.clone();
            async move {
                sender.send(body).await.unwrap();
                StatusCode::SERVICE_UNAVAILABLE
            }
        }));
        let listener = TcpListener::bind((Ipv4Addr::LOCALHOST, 0)).await.unwrap();
        let server = origin(&format!("http://{}", listener.local_addr().unwrap())).unwrap();
        let service = tokio::spawn(async move { axum::serve(listener, router).await.unwrap() });
        seed_vault_test_account(server.as_str(), "member").await;
        for _ in 0..2 {
            let mut stored = saved().unwrap().unwrap();
            assert!(refresh_access(&http(&server).unwrap(), &server, &mut stored).await.is_err());
        }
        let first = requests.recv().await.unwrap();
        assert_eq!(first, requests.recv().await.unwrap());
        let stored = saved().unwrap().unwrap();
        let field = url::form_urlencoded::parse(first.as_bytes()).find(|(k, _)| k == "retry_secret").unwrap().1;
        assert!(valid_token(&field));
        assert_eq!(stored.retry_secret.as_deref(), Some(field.as_ref()));
        clear_vault_test_account().await;
        service.abort();
    }

    #[cfg(desktop)]
    #[tokio::test]
    async fn server_info_reads_features_and_treats_old_servers_as_unknown() {
        let _account = VAULT_TEST_ACCOUNT.lock().await;
        for (body, expected) in [
            (
                r#"{"username":"member","server":{"version":"v1","commit":"abc","features":["preferences","terminal_history"]}}"#,
                Some(ServerInfo {
                    version: "v1".into(),
                    commit: "abc".into(),
                    features: vec!["preferences".into(), "terminal_history".into()],
                }),
            ),
            (r#"{"username":"member"}"#, None),
        ] {
            let router = Router::new().route("/api/v1/me", get(move || async move { body }));
            let listener = TcpListener::bind((Ipv4Addr::LOCALHOST, 0)).await.unwrap();
            let url = format!("http://{}", listener.local_addr().unwrap());
            let service = tokio::spawn(async move { axum::serve(listener, router).await.unwrap() });
            let account = seed_vault_test_account(&url, "member").await;
            let info = sync_account_server(account.device_id.clone()).await;
            clear_vault_test_account().await;
            service.abort();
            assert_eq!(info.unwrap(), expected);
        }
    }

    #[cfg(desktop)]
    #[tokio::test]
    async fn organization_messages_are_read_and_reported_seen() {
        use axum::extract::Path;
        let _account = VAULT_TEST_ACCOUNT.lock().await;
        assert!(sync_account_messages(true).await.unwrap().is_none(), "signed out");
        const ID: &str = "70000000-0000-4000-8000-000000000041";
        let body = format!(
            r#"{{"messages":[
                {{"id":"{ID}","organization_id":"x","organization_name":"Example\u0007 Team","title":"Hello","body":"a\nb",
                  "persistent":true,"until":"2027-01-05","created_at":"2026-12-29T10:00:00Z","seen":true}},
                {{"id":"../me","organization_name":"x","title":"bad id","created_at":"2026-12-29T10:00:00Z"}}]}}"#
        );
        let seen = Arc::new(std::sync::Mutex::new(Vec::new()));
        let router = Router::new()
            .route("/api/v1/messages", get(move || async move { body }))
            .route("/api/v1/messages/{id}/seen", axum::routing::post({
                let seen = seen.clone();
                move |Path(id): Path<String>| async move {
                    seen.lock().unwrap().push(id);
                    StatusCode::NO_CONTENT
                }
            }));
        let listener = TcpListener::bind((Ipv4Addr::LOCALHOST, 0)).await.unwrap();
        let url = format!("http://{}", listener.local_addr().unwrap());
        let service = tokio::spawn(async move { axum::serve(listener, router).await.unwrap() });
        let account = seed_vault_test_account(&url, "member").await;
        let messages = sync_account_messages(true).await;
        let reported = sync_account_message_seen(account.clone(), ID.into()).await;
        let refused = sync_account_message_seen(account.clone(), "../me".into()).await;
        // The same person signed in again is a new device, not this one.
        seed_vault_test_account(&url, "member").await;
        let other_device = sync_account_message_seen(account.clone(), ID.into()).await;
        clear_vault_test_account().await;
        service.abort();

        // A server without messages.
        let listener = TcpListener::bind((Ipv4Addr::LOCALHOST, 0)).await.unwrap();
        let url = format!("http://{}", listener.local_addr().unwrap());
        let service = tokio::spawn(async move { axum::serve(listener, Router::new()).await.unwrap() });
        seed_vault_test_account(&url, "member").await;
        let older = sync_account_messages(true).await;
        clear_vault_test_account().await;
        service.abort();

        let answer = messages.unwrap().unwrap();
        assert!(answer.account == account);
        let messages = answer.messages;
        assert_eq!(messages.len(), 1);
        assert_eq!(messages[0].organization_name, "Example Team");
        assert_eq!(messages[0].body, "a\nb");
        assert!(messages[0].persistent && messages[0].seen);
        assert_eq!(messages[0].until.as_deref(), Some("2027-01-05"));
        reported.unwrap();
        assert!(refused.is_err());
        assert_eq!(other_device, Err(REVOKED));
        assert_eq!(*seen.lock().unwrap(), [ID]);
        assert!(older.unwrap().unwrap().messages.is_empty());
    }

    #[cfg(desktop)]
    #[tokio::test]
    async fn organization_messages_are_read_page_by_page() {
        let _account = VAULT_TEST_ACCOUNT.lock().await;
        let queries = Arc::new(std::sync::Mutex::new(Vec::new()));
        let router = Router::new().route("/api/v1/messages", get({
            let queries = queries.clone();
            move |uri: Uri| async move {
                let query = uri.query().unwrap_or_default().to_owned();
                // Three pages; the second repeats a message of the first.
                let (from, next) = match query.split_once("&after=") {
                    None => (0, r#","next":"1.a b""#),
                    Some((_, "1.a+b")) => (49, r#","next":"2""#),
                    Some(_) => (99, ""),
                };
                queries.lock().unwrap().push(query);
                let messages: Vec<_> = (from..from + 50).map(|i| format!(
                    r#"{{"id":"70000000-0000-4000-8000-{i:012}","organization_name":"x","title":"{i}","created_at":"2026-12-29T10:00:00Z"}}"#
                )).collect();
                format!(r#"{{"messages":[{}]{next}}}"#, messages.join(","))
            }
        }));
        let listener = TcpListener::bind((Ipv4Addr::LOCALHOST, 0)).await.unwrap();
        let url = format!("http://{}", listener.local_addr().unwrap());
        let service = tokio::spawn(async move { axum::serve(listener, router).await.unwrap() });
        seed_vault_test_account(&url, "member").await;
        let unseen = sync_account_messages(true).await;
        let all = sync_account_messages(false).await;
        clear_vault_test_account().await;
        service.abort();

        let titles: Vec<_> = unseen.unwrap().unwrap().messages.into_iter().map(|message| message.title).collect();
        assert_eq!(titles, (0..149).map(|i| i.to_string()).collect::<Vec<_>>());
        assert_eq!(all.unwrap().unwrap().messages.len(), 149);
        assert_eq!(*queries.lock().unwrap(), [
            "unseen=true", "unseen=true&after=1.a+b", "unseen=true&after=2",
            "unseen=false", "unseen=false&after=1.a+b", "unseen=false&after=2",
        ]);
    }

    /// The account changes while a request is in flight and its server then
    /// answers 401: the new account's credentials must not go to that server,
    /// for a receipt or for a request with a looser account check.
    #[cfg(desktop)]
    #[tokio::test]
    async fn a_retry_never_sends_another_accounts_credentials() {
        use axum::http::{HeaderMap, Method};
        let _account = VAULT_TEST_ACCOUNT.lock().await;
        for receipt in [true, false] {
            const NEW: &str = "http://127.0.0.1:9/";
            let requests = Arc::new(std::sync::Mutex::new(Vec::new()));
            let router = Router::new().fallback({
                let requests = requests.clone();
                move |method: Method, uri: Uri, headers: HeaderMap, body: String| async move {
                    let authorization = headers.get("authorization").and_then(|v| v.to_str().ok()).unwrap_or_default();
                    requests.lock().unwrap().push(format!("{method} {uri} {authorization} {body}"));
                    seed_vault_test_tokens(NEW, "other", "new-access".into(), "new-refresh".into(), "new-device".into()).await;
                    StatusCode::UNAUTHORIZED
                }
            });
            let listener = TcpListener::bind((Ipv4Addr::LOCALHOST, 0)).await.unwrap();
            let url = format!("http://{}", listener.local_addr().unwrap());
            let service = tokio::spawn(async move { axum::serve(listener, router).await.unwrap() });
            let account = seed_vault_test_account(&url, "member").await;
            let result = if receipt {
                sync_account_message_seen(account, "70000000-0000-4000-8000-000000000041".into()).await
            } else {
                account_request(|_| true, |http, server| http.get(endpoint(server, "/api/v1/me"))).await.map(|_| ())
            };
            let current = account_status();
            clear_vault_test_account().await;
            service.abort();

            assert_eq!(result, Err(REVOKED));
            let requests = requests.lock().unwrap();
            assert_eq!(requests.len(), 1, "{requests:?}");
            assert!(!requests[0].contains("new-"), "{requests:?}");
            // The new account stays signed in.
            assert!(current.unwrap().is_some_and(|account| account.server == NEW && account.username == "other"));
        }
    }

    #[cfg(desktop)]
    #[tokio::test]
    async fn blocked_event_route_does_not_block_sync_or_require_sign_in() {
        let _account = VAULT_TEST_ACCOUNT.lock().await;
        let entered = Arc::new(Notify::new());
        let finish = Arc::new(Notify::new());
        let router = Router::new()
            .route("/api/v1/events", get({
                let entered = entered.clone();
                let finish = finish.clone();
                move || {
                    let entered = entered.clone();
                    let finish = finish.clone();
                    async move {
                        entered.notify_one();
                        finish.notified().await;
                        StatusCode::UNAUTHORIZED
                    }
                }
            }))
            .route("/api/v1/me", get(|| async { r#"{"username":"member"}"# }));
        let listener = TcpListener::bind((Ipv4Addr::LOCALHOST, 0)).await.unwrap();
        let url = format!("http://{}", listener.local_addr().unwrap());
        let service = tokio::spawn(async move { axum::serve(listener, router).await.unwrap() });
        let account = seed_vault_test_account(&url, "member").await;
        let stream = tokio::spawn({
            let account = account.clone();
            async move { event_stream(&account).await }
        });
        tokio::time::timeout(Duration::from_secs(3), entered.notified()).await.unwrap();
        let check = tokio::time::timeout(
            Duration::from_secs(3), sync_account_server(account.device_id.clone()),
        ).await;
        finish.notify_one();
        let reply = stream.await.unwrap();
        let still_signed_in = account_status().unwrap().as_ref() == Some(&account);
        clear_vault_test_account().await;
        service.abort();
        assert!(check.unwrap().is_ok(), "an SSE handshake held the account lock");
        assert_eq!(reply.unwrap().status(), StatusCode::UNAUTHORIZED);
        assert!(still_signed_in, "the route-specific 401 signed out the account");
    }

    #[cfg(desktop)]
    #[tokio::test]
    async fn organization_listing_runs_beside_a_slow_preference_report() {
        use axum::routing::put;

        let _account = VAULT_TEST_ACCOUNT.lock().await;
        let entered = Arc::new(Notify::new());
        let finish = Arc::new(Notify::new());
        let router = Router::new()
            .route(
                "/api/v1/device/preferences",
                put({
                    let entered = entered.clone();
                    let finish = finish.clone();
                    move || async move {
                        entered.notify_one();
                        finish.notified().await;
                        StatusCode::NO_CONTENT
                    }
                }),
            )
            .route("/api/v1/organizations", get(|| async { "[]" }));
        let listener = TcpListener::bind((Ipv4Addr::LOCALHOST, 0)).await.unwrap();
        let url = format!("http://{}", listener.local_addr().unwrap());
        let service = tokio::spawn(async move { axum::serve(listener, router).await.unwrap() });
        let account = seed_vault_test_account(&url, "member").await;
        let report = tokio::spawn(sync_account_report_preferences(
            account.device_id.clone(),
            DevicePreferenceReport {
                sync_enabled: false,
                share_local_values: false,
                modes: BTreeMap::new(),
                local_values: BTreeMap::new(),
            },
        ));
        tokio::time::timeout(Duration::from_secs(5), entered.notified())
            .await
            .unwrap();
        // A slow transfer must not hold the account lock: the listing finishes
        // while the report is still waiting for its response.
        let organizations = tokio::time::timeout(
            Duration::from_secs(5),
            crate::vault::manager::VaultManager::organizations(&account),
        )
        .await
        .expect("organization listing waited for a slow report");
        finish.notify_one();
        let report_result = report.await;
        clear_vault_test_account().await;
        service.abort();
        report_result.unwrap().unwrap();
        assert!(organizations.unwrap().is_empty());
    }

    #[cfg(desktop)]
    #[tokio::test]
    async fn managed_policy_ignores_unavailable_and_invalid_responses() {
        let _account = VAULT_TEST_ACCOUNT.lock().await;
        let responses = [
            (StatusCode::NOT_FOUND, "{}"),
            (StatusCode::UNAUTHORIZED, "{}"),
            (StatusCode::SERVICE_UNAVAILABLE, "{}"),
            (StatusCode::OK, "{"),
            (StatusCode::OK, "slow-response"),
            (StatusCode::OK, r#"{"version":1,"device_id":"different","username":"member","state":"suspended","removals":[]}"#),
        ];
        for (status, body) in responses {
            let entered = Arc::new(Notify::new());
            let request_entered = entered.clone();
            let router = Router::new()
                .route(
                    "/api/v1/device-vault-policy",
                    get(move || {
                        let request_entered = request_entered.clone();
                        async move {
                            if body == "slow-response" {
                                request_entered.notify_one();
                                tokio::time::sleep(Duration::from_secs(4)).await;
                            }
                            (status, body)
                        }
                    }),
                )
                .route("/normal-sync", get(|| async { StatusCode::NO_CONTENT }));
            let listener = TcpListener::bind((Ipv4Addr::LOCALHOST, 0)).await.unwrap();
            let url = format!("http://{}", listener.local_addr().unwrap());
            let service = tokio::spawn(async move { axum::serve(listener, router).await.unwrap() });
            seed_vault_test_account(&url, "member").await;
            if body == "slow-response" {
                let policy = tokio::spawn(managed_vault_policy(false));
                tokio::time::timeout(Duration::from_secs(2), entered.notified()).await.unwrap();
                let server = origin(&url).unwrap();
                let response = vault_request(&server, "member", |http| {
                    http.get(endpoint(&server, "/normal-sync"))
                }).await.unwrap();
                assert_eq!(response.status(), StatusCode::NO_CONTENT);
                assert!(policy.await.unwrap().is_none());
            } else {
                assert!(managed_vault_policy(false).await.is_none());
            }
            assert!(account_status().unwrap().is_some());
            service.abort();
        }
        clear_vault_test_account().await;
    }

    #[test]
    fn sync_origins_require_https_or_loopback() {
        assert!(origin("https://sync.example.com").is_ok());
        assert!(origin("http://127.0.0.1:8080").is_ok());
        for invalid in [
            "http://sync.example.com",
            "https://user@sync.example.com",
            "https://sync.example.com/base",
            "https://sync.example.com/#token",
        ] {
            assert!(origin(invalid).is_err(), "accepted {invalid}");
        }
    }

    #[test]
    fn mobile_pairing_accepts_only_a_server_origin_and_pairing_secret() {
        let secret = random_token();
        let code = format!("reachercm-pair1:https://sync.example.com:8443#{secret}");
        let (server, parsed) = parse_pairing(&code).unwrap();
        assert_eq!(server.as_str(), "https://sync.example.com:8443/");
        assert_eq!(parsed, secret);
        assert!(
            parse_pairing(&format!("reachercm-pair1:http://sync.example.com#{secret}")).is_err()
        );
        assert!(parse_pairing(&format!(
            "reachercm-pair1:https://sync.example.com/path#{secret}"
        ))
        .is_err());
        assert!(parse_pairing("reachercm-pair1:https://sync.example.com#wrong").is_err());
        assert!(parse_pairing(&format!("reachercm-account-link1:{secret}")).is_err());
    }

    #[cfg(desktop)]
    #[tokio::test]
    async fn phone_waits_for_approval_and_uses_the_same_private_proof() {
        use axum::{body::Bytes, routing::post, Json};
        use std::sync::atomic::{AtomicUsize, Ordering};

        let _ = crate::tls::ring_provider().install_default();
        let proof = Arc::new(Mutex::new(String::new()));
        let polls = Arc::new(AtomicUsize::new(0));
        let device_id = random_token();
        let router = Router::new()
            .route(
                "/api/v1/device-pairing/claim",
                post({
                    let proof = proof.clone();
                    move |body: Bytes| async move {
                        let form: BTreeMap<_, _> =
                            url::form_urlencoded::parse(&body).into_owned().collect();
                        assert_eq!(form["platform"], "Android");
                        assert_eq!(form["device_name"], "Test phone");
                        *proof.lock().await = form["proof"].clone();
                        Json(serde_json::json!({"code": "123456"}))
                    }
                }),
            )
            .route(
                "/api/v1/device-pairing/redeem",
                post({
                    let device_id = device_id.clone();
                    let polls = polls.clone();
                    move |body: Bytes| async move {
                        let form: BTreeMap<_, _> =
                            url::form_urlencoded::parse(&body).into_owned().collect();
                        assert_eq!(form["proof"], *proof.lock().await);
                        if polls.fetch_add(1, Ordering::Relaxed) == 0 {
                            return StatusCode::ACCEPTED.into_response();
                        }
                        Json(serde_json::json!({
                            "access_token": random_token(), "refresh_token": random_token(),
                            "device_id": device_id, "expires_in": 900,
                        }))
                        .into_response()
                    }
                }),
            );
        let listener = TcpListener::bind((Ipv4Addr::LOCALHOST, 0)).await.unwrap();
        let origin = Url::parse(&format!("http://{}", listener.local_addr().unwrap())).unwrap();
        let service = tokio::spawn(async move { axum::serve(listener, router).await.unwrap() });
        let tokens = pair_device(
            &http(&origin).unwrap(),
            &origin,
            &random_token(),
            "Test phone",
            "Android",
            |code| {
                assert_eq!(code, "123456");
                Ok(())
            },
        )
        .await
        .unwrap();
        assert_eq!(tokens.device_id, device_id);
        assert_eq!(polls.load(Ordering::Relaxed), 2);
        service.abort();
    }

    #[test]
    fn callback_requires_one_matching_state_and_one_valid_result() {
        let state = random_token();
        let code = random_token();
        assert_eq!(
            callback_code(&format!("state={state}&code={code}"), &state),
            Some(Ok(code.clone()))
        );
        assert_eq!(
            callback_code(&format!("error=access_denied&state={state}"), &state),
            Some(Err(CANCELED))
        );
        assert_eq!(
            callback_code(&format!("state=other&code={code}"), &state),
            None
        );
        assert_eq!(
            callback_code(&format!("state={state}&state=other&code={code}"), &state),
            None
        );
    }
}

#[path = "sync_vault_enrollment.rs"]
pub mod vault_enrollment;

// Reacher Link: agents in an organization's networks, reached through the
// Sync server's hub (see `crate::route::link`).

/// An agent the signed-in account may use.
#[derive(Debug, Clone, Deserialize, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct LinkAgentView {
    pub id: String,
    pub name: String,
    #[serde(default, alias = "organization_name")]
    pub organization_name: String,
    #[serde(default)]
    pub mode: String,
    #[serde(default)]
    pub allow: String,
    #[serde(default)]
    pub online: bool,
}

/// The agents of the signed-in account, with the account's server.
#[derive(Debug, Clone, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct LinkAgentsView {
    pub server: String,
    pub agents: Vec<LinkAgentView>,
}

/// A connect pass from the Sync server.
#[derive(Deserialize, Clone)]
pub(crate) struct LinkPass {
    pub pass: String,
    pub hub_url: String,
    pub agent_public_key: String,
}

#[derive(Deserialize)]
struct LinkAgentsAnswer {
    agents: Vec<LinkAgentView>,
}

/// A Reacher Link refusal as a translation key; the server's codes are
/// listed in its OpenAPI contract.
fn link_refusal(code: &str) -> &'static str {
    match code {
        "two_factor_required" => "reacher_link.error_two_factor",
        "agent_access_denied" | "agent_not_found" => "reacher_link.error_access",
        "target_not_allowed" => "reacher_link.error_target",
        "agent_not_linked" => "reacher_link.error_not_linked",
        "link_unavailable" => "reacher_link.error_unavailable",
        _ => SERVER_ERROR,
    }
}

async fn link_error(response: Response) -> &'static str {
    #[derive(Deserialize)]
    struct Refusal {
        #[serde(default)]
        error: String,
    }
    match response.status() {
        StatusCode::NOT_FOUND | StatusCode::METHOD_NOT_ALLOWED => "reacher_link.error_unavailable",
        _ => match response.sync_json::<Refusal>().await {
            Ok(refusal) => link_refusal(&refusal.error),
            Err(_) => SERVER_ERROR,
        },
    }
}

/// The Reacher Link agents the signed-in account may use; `None` when no
/// account is signed in.
#[tauri::command]
pub async fn link_agents() -> Result<Option<LinkAgentsView>> {
    let Some(stored) = saved()?.filter(|stored| !stored.needs_sign_in) else { return Ok(None) };
    let server = stored.account.server.clone();
    let response = account_request(
        |account| account.server == server,
        |http, origin| http.get(endpoint(origin, "/api/v1/link/agents")),
    )
    .await?;
    if response.status() != StatusCode::OK {
        return Err(link_error(response).await);
    }
    let mut answer = response.sync_json::<LinkAgentsAnswer>().await.map_err(|_| SERVER_ERROR)?;
    answer.agents.truncate(1024);
    for agent in &mut answer.agents {
        for text in [&mut agent.name, &mut agent.organization_name] {
            text.retain(|c| !c.is_control());
            text.truncate(text.char_indices().nth(128).map_or(text.len(), |(i, _)| i));
        }
    }
    Ok(Some(LinkAgentsView { server, agents: answer.agents }))
}

/// A single-use pass to `host:port` through `agent`, from the account
/// signed in to `server`.
pub(crate) async fn link_pass(server: &str, agent: &str, host: &str, port: u16) -> Result<LinkPass> {
    let body = serde_json::json!({ "agent_id": agent, "host": host, "port": port });
    let response = account_request(
        |account| account.server == server,
        |http, origin| http.post(endpoint(origin, "/api/v1/link/passes")).json(&body),
    )
    .await?;
    if response.status() != StatusCode::OK {
        return Err(link_error(response).await);
    }
    response.sync_json::<LinkPass>().await.map_err(|_| SERVER_ERROR)
}

// Messages an organization's owner or admins post on the Sync server for
// its members, shown in the popup at start (src/lib/state/news.svelte.ts).

/// A current message for the signed-in account.
#[derive(Debug, Clone, Deserialize, Serialize, PartialEq, Eq)]
#[serde(rename_all(serialize = "camelCase"))]
pub struct OrganizationMessage {
    pub id: String,
    pub organization_name: String,
    pub title: String,
    #[serde(default)]
    pub body: String,
    /// Shown at every start; otherwise once per account.
    #[serde(default)]
    pub persistent: bool,
    /// Last day shown, YYYY-MM-DD; without it, until removed.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub until: Option<String>,
    pub created_at: String,
    /// Already shown to this account, on this or another device.
    #[serde(default)]
    pub seen: bool,
}

#[derive(Deserialize)]
struct MessagesAnswer {
    messages: Vec<OrganizationMessage>,
    /// Where the next page starts; absent on the last one.
    #[serde(default)]
    next: Option<String>,
}

/// Messages with the account they were read for. The app drops them when
/// that account is no longer the signed-in one.
#[derive(Serialize)]
pub struct AccountMessages {
    account: AccountView,
    messages: Vec<OrganizationMessage>,
}

/// Pages read at most, 50 messages each, in case a server never ends them.
const MESSAGE_PAGES: usize = 40;

/// The current messages of the account's organizations; `None` when signed
/// out, no messages on a server too old to have them. With `unseen`, the
/// server leaves out one-time messages the account has been shown.
#[tauri::command]
pub async fn sync_account_messages(unseen: bool) -> Result<Option<AccountMessages>> {
    let Some(account) = account_status()? else { return Ok(None) };
    let mut messages = Vec::new();
    let mut known = std::collections::HashSet::new();
    let mut after: Option<String> = None;
    for _ in 0..MESSAGE_PAGES {
        let response = account_request(
            |current| *current == account,
            |http, server| {
                let mut url = endpoint(server, "/api/v1/messages");
                url.query_pairs_mut().append_pair("unseen", if unseen { "true" } else { "false" });
                if let Some(after) = &after {
                    url.query_pairs_mut().append_pair("after", after);
                }
                http.get(url)
            },
        )
        .await?;
        match response.status() {
            StatusCode::OK => {}
            StatusCode::NOT_FOUND | StatusCode::METHOD_NOT_ALLOWED => break,
            _ => return Err(SERVER_ERROR),
        }
        let page = response.sync_json::<MessagesAnswer>().await.map_err(|_| SERVER_ERROR)?;
        for mut message in page.messages {
            // The popup needs unique ids.
            if uuid::Uuid::parse_str(&message.id).is_err() || !known.insert(message.id.clone()) {
                continue;
            }
            for text in [&mut message.organization_name, &mut message.title] {
                text.retain(|c| !c.is_control());
                text.truncate(text.char_indices().nth(200).map_or(text.len(), |(i, _)| i));
            }
            let body = &mut message.body;
            body.truncate(body.char_indices().nth(8000).map_or(body.len(), |(i, _)| i));
            messages.push(message);
        }
        after = page.next.filter(|next| !next.is_empty() && next.len() <= 256);
        if after.is_none() {
            break;
        }
    }
    Ok(Some(AccountMessages { account, messages }))
}

/// Tell the server that `account` has been shown a message, so its other
/// devices leave it out. Refused once another account, or another sign-in of
/// the same one, has taken its place. A message removed meanwhile is fine.
#[tauri::command]
pub async fn sync_account_message_seen(account: AccountView, id: String) -> Result<()> {
    let id = uuid::Uuid::parse_str(&id).map_err(|_| SERVER_ERROR)?;
    let response = account_request(
        |current| *current == account,
        |http, server| http.post(endpoint(server, &format!("/api/v1/messages/{id}/seen"))),
    )
    .await?;
    match response.status() {
        StatusCode::NO_CONTENT | StatusCode::NOT_FOUND => Ok(()),
        _ => Err(SERVER_ERROR),
    }
}
