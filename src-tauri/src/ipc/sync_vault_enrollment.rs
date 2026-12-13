use crate::http::SyncJson;
use super::{account_request, endpoint, valid_token, AccountView, Result as AccountResult};
use crate::state::AppState;
use crate::vault::manager::{request_sync, VaultManager, SYNC_OPERATIONS};
use base64::{engine::general_purpose::URL_SAFE_NO_PAD as BASE64, Engine};
use chacha20poly1305::{aead::Aead, KeyInit, XChaCha20Poly1305, XNonce};
use reqwest::StatusCode;
use serde::{Deserialize, Serialize};
use sha2::{Digest, Sha256};
use std::time::{Duration, Instant};
use tauri::{Emitter, State};
use tokio::sync::Mutex;
use x25519_dalek::{PublicKey, StaticSecret};
use zeroize::Zeroizing;

const ERROR: &str = "sync_account.link_failed";
const EXPIRED: &str = "sync_account.link_expired";
const LIFETIME: Duration = Duration::from_secs(300);
const MAX_PAYLOAD: usize = 64 * 1024;

static RECIPIENT: Mutex<Option<Enrollment>> = Mutex::const_new(None);
static APPROVER: Mutex<Option<Enrollment>> = Mutex::const_new(None);

struct Enrollment {
    id: String,
    account: AccountView,
    secret: StaticSecret,
    peer: Option<PublicKey>,
    commitment: String,
    created: Instant,
}

#[derive(Deserialize)]
#[serde(rename_all = "camelCase")]
struct Relay {
    id: String,
    commitment: String,
    sender_key: String,
    recipient_key: String,
    ciphertext: String,
}

#[derive(Serialize, Deserialize)]
pub struct PendingVaultEnrollment {
    id: String,
    label: String,
    platform: String,
}

#[derive(Serialize)]
#[serde(rename_all = "camelCase")]
pub struct VaultEnrollmentStatus {
    code: Option<String>,
    ready: bool,
}

async fn send(
    account: &AccountView,
    action: &'static str,
    id: &str,
    value: &str,
) -> AccountResult<Relay> {
    let body = url::form_urlencoded::Serializer::new(String::new())
        .append_pair("id", id)
        .append_pair("value", value)
        .finish();
    let response = account_request(
        |current| current == account,
        |http, server| {
            http.post(endpoint(
                server,
                &format!("/api/v1/vault-device-links/{action}"),
            ))
            .header(
                reqwest::header::CONTENT_TYPE,
                "application/x-www-form-urlencoded",
            )
            .body(body.clone())
        },
    )
    .await?;
    match response.status() {
        StatusCode::OK => response.sync_json().await.map_err(|_| ERROR),
        StatusCode::GONE => Err(EXPIRED),
        StatusCode::NOT_FOUND => Err("sync_account.link_server_upgrade"),
        StatusCode::CONFLICT => Err(conflict_reason(&response.bytes().await.unwrap_or_default())),
        _ => Err(ERROR),
    }
}

/// Why the server refused a claim of a request that is still open.
fn conflict_reason(body: &[u8]) -> &'static str {
    #[derive(Deserialize)]
    struct Refusal {
        error: String,
    }
    match serde_json::from_slice::<Refusal>(body).map(|refusal| refusal.error) {
        Ok(reason) if reason == "own_request" => "sync_account.link_own_request",
        Ok(reason) if reason == "other_account" => "sync_account.link_other_account",
        Ok(reason) if reason == "already_claimed" => "sync_account.link_already_claimed",
        _ => ERROR,
    }
}

fn account() -> AccountResult<AccountView> {
    super::account_status()?.ok_or(super::REVOKED)
}

fn enrollment<'a>(
    session: &'a mut Option<Enrollment>,
    id: &str,
) -> AccountResult<&'a mut Enrollment> {
    if session
        .as_ref()
        .is_some_and(|session| session.created.elapsed() >= LIFETIME)
    {
        *session = None;
    }
    session
        .as_mut()
        .filter(|session| session.id == id)
        .ok_or(EXPIRED)
}

fn public_key(encoded: &str) -> AccountResult<PublicKey> {
    let bytes: [u8; 32] = BASE64
        .decode(encoded)
        .map_err(|_| ERROR)?
        .try_into()
        .map_err(|_| ERROR)?;
    Ok(PublicKey::from(bytes))
}

fn commitment(key: &PublicKey) -> String {
    let mut digest = Sha256::new();
    digest.update(b"reachercm-vault-enrollment-commitment-v1");
    digest.update(key.as_bytes());
    BASE64.encode(digest.finalize())
}

// A recipient commits before the approver reveals their public key. A relay
// that substitutes both keys has to commit before it can compute either
// device's short authentication string for the substituted transcript.
fn pairing_keys(
    session: &Enrollment,
    recipient: &PublicKey,
    sender: &PublicKey,
    peer: &PublicKey,
) -> AccountResult<(String, Zeroizing<[u8; 32]>)> {
    let shared = session.secret.diffie_hellman(peer);
    if !shared.was_contributory() {
        return Err(ERROR);
    }
    let mut transcript = Sha256::new();
    transcript.update(b"reachercm-vault-enrollment-v1");
    for value in [
        session.id.as_bytes(),
        session.account.server.as_bytes(),
        session.account.username.as_bytes(),
        recipient.as_bytes(),
        sender.as_bytes(),
    ] {
        transcript.update((value.len() as u64).to_be_bytes());
        transcript.update(value);
    }
    let key_derivation = hkdf::Hkdf::<Sha256>::new(Some(&transcript.finalize()), shared.as_bytes());
    let mut code = Zeroizing::new([0; 4]);
    let mut key = Zeroizing::new([0; 32]);
    key_derivation
        .expand(b"comparison", &mut *code)
        .map_err(|_| ERROR)?;
    key_derivation
        .expand(b"transfer", &mut *key)
        .map_err(|_| ERROR)?;
    Ok((format!("{:06}", u32::from_be_bytes(*code) % 1_000_000), key))
}

#[tauri::command]
pub async fn sync_vault_enrollment_pending() -> AccountResult<Vec<PendingVaultEnrollment>> {
    let response = account_request(
        |_| true,
        |http, server| http.get(endpoint(server, "/api/v1/vault-device-links")),
    )
    .await?;
    match response.status() {
        StatusCode::OK => response.sync_json().await.map_err(|_| ERROR),
        StatusCode::NOT_FOUND => Ok(Vec::new()),
        _ => Err(ERROR),
    }
}

#[tauri::command]
pub async fn sync_vault_enrollment_start() -> AccountResult<String> {
    let mut next = RECIPIENT.lock().await;
    let account = account()?;
    let secret = StaticSecret::from(rand::random::<[u8; 32]>());
    let commitment = commitment(&PublicKey::from(&secret));
    let relay = send(&account, "start", "", &commitment).await?;
    if !valid_token(&relay.id) {
        return Err(ERROR);
    }
    *next = Some(Enrollment {
        id: relay.id.clone(),
        account,
        secret,
        commitment,
        peer: None,
        created: Instant::now(),
    });
    Ok(relay.id)
}

#[tauri::command]
pub async fn sync_vault_enrollment_claim(
    id: String,
    state: State<'_, AppState>,
) -> std::result::Result<(), String> {
    let mut next = APPROVER.lock().await;
    let account = account()?;
    check_can_approve(&*state.vault_manager.lock().await, &account).await?;
    let secret = StaticSecret::from(rand::random::<[u8; 32]>());
    let relay = send(
        &account,
        "claim",
        &id,
        &BASE64.encode(PublicKey::from(&secret).as_bytes()),
    )
    .await?;
    if !valid_token(&relay.commitment) {
        return Err(ERROR.into());
    }
    *next = Some(Enrollment {
        id,
        account,
        secret,
        commitment: relay.commitment,
        peer: None,
        created: Instant::now(),
    });
    Ok(())
}

async fn check_can_approve(
    manager: &VaultManager,
    account: &AccountView,
) -> std::result::Result<(), String> {
    // Validate that the approver has an unlocked account vault before claiming.
    manager
        .export_account_device(account)
        .await
        .map(|_| ())
        .map_err(|error| error.to_string())
}

#[tauri::command]
pub async fn sync_vault_enrollment_status(
    id: String,
    approve: bool,
) -> AccountResult<VaultEnrollmentStatus> {
    let mut slot = if approve {
        APPROVER.lock().await
    } else {
        RECIPIENT.lock().await
    };
    let session = enrollment(&mut slot, &id)?;
    let relay = send(&session.account, "status", &id, "").await?;
    let own = PublicKey::from(&session.secret);
    if relay.sender_key.is_empty() || (approve && relay.recipient_key.is_empty()) {
        return Ok(VaultEnrollmentStatus {
            code: None,
            ready: false,
        });
    }
    let other = public_key(if approve {
        &relay.recipient_key
    } else {
        &relay.sender_key
    })?;
    if session
        .peer
        .as_ref()
        .is_some_and(|previous| previous != &other)
        || (approve && commitment(&other) != session.commitment)
        || relay.commitment != session.commitment
    {
        return Err(ERROR);
    }
    let (recipient, sender) = if approve {
        (&other, &own)
    } else {
        (&own, &other)
    };
    let (code, _) = pairing_keys(session, recipient, sender, &other)?;
    // Pin the sender key before revealing the committed recipient key.
    session.peer = Some(other);
    if !approve && relay.recipient_key.is_empty() {
        send(
            &session.account,
            "reveal",
            &id,
            &BASE64.encode(own.as_bytes()),
        )
        .await?;
    }
    if !approve && !relay.recipient_key.is_empty() && public_key(&relay.recipient_key)? != own {
        return Err(ERROR);
    }
    Ok(VaultEnrollmentStatus {
        code: Some(code),
        ready: !relay.ciphertext.is_empty(),
    })
}

#[tauri::command]
pub async fn sync_vault_enrollment_approve(
    id: String,
    state: State<'_, AppState>,
) -> std::result::Result<(), String> {
    let mut slot = APPROVER.lock().await;
    let session = enrollment(&mut slot, &id)?;
    let peer = session.peer.as_ref().ok_or(ERROR)?;
    let (_, key) = pairing_keys(session, peer, &PublicKey::from(&session.secret), peer)?;
    let payload = state
        .vault_manager
        .lock()
        .await
        .export_account_device(&session.account)
        .await
        .map_err(|error| error.to_string())?;
    let nonce = rand::random::<[u8; 24]>();
    let mut ciphertext = nonce.to_vec();
    ciphertext.extend(
        XChaCha20Poly1305::new_from_slice(&*key)
            .map_err(|_| ERROR)?
            .encrypt(&XNonce::from(nonce), payload.as_slice())
            .map_err(|_| ERROR)?,
    );
    if ciphertext.len() > MAX_PAYLOAD {
        return Err(ERROR.into());
    }
    send(&session.account, "deliver", &id, &BASE64.encode(ciphertext)).await?;
    *slot = None;
    Ok(())
}

#[derive(Serialize)]
#[serde(rename_all = "camelCase")]
pub struct VaultEnrollmentResult {
    organization_failures: usize,
    personal_pending: bool,
}

#[tauri::command]
pub async fn sync_vault_enrollment_finish(
    id: String,
    app: tauri::AppHandle,
    state: State<'_, AppState>,
) -> std::result::Result<VaultEnrollmentResult, String> {
    let mut slot = RECIPIENT.lock().await;
    let session = enrollment(&mut slot, &id)?;
    let relay = send(&session.account, "status", &id, "").await?;
    let peer = session.peer.as_ref().ok_or(ERROR)?;
    if public_key(&relay.sender_key)? != *peer || relay.commitment != session.commitment {
        return Err(ERROR.into());
    }
    let (_, key) = pairing_keys(session, &PublicKey::from(&session.secret), peer, peer)?;
    let ciphertext = BASE64.decode(relay.ciphertext).map_err(|_| ERROR)?;
    if !(40..=MAX_PAYLOAD).contains(&ciphertext.len()) {
        return Err(ERROR.into());
    }
    let (nonce, body) = ciphertext.split_at(24);
    let nonce = XNonce::from(<[u8; 24]>::try_from(nonce).map_err(|_| ERROR)?);
    let payload = Zeroizing::new(
        XChaCha20Poly1305::new_from_slice(&*key)
            .map_err(|_| ERROR)?
            .decrypt(&nonce, body)
            .map_err(|_| ERROR)?,
    );
    let approved_account = session.account.clone();
    let (organizations, personal_pending) = {
        let _operation = SYNC_OPERATIONS.write().await;
        let mut manager = state.vault_manager.lock().await;
        if account()? != approved_account {
            return Err(super::REVOKED.into());
        }
        let result = manager
            .import_account_device(&payload, &approved_account)
            .await
            .map_err(|error| error.to_string())?;
        crate::pwmanager::forget_all();
        result
    };
    request_sync();

    // Opening an organization installs its grant before the first download.
    // Each vault gets a separate attempt even if another one fails.
    let mut failed = 0;
    for item in organizations {
        let _operation = SYNC_OPERATIONS.write().await;
        let mut manager = state.vault_manager.lock().await;
        if manager
            .open_organization_vault(
                &approved_account,
                item.organization,
                item.vault,
                Some(&item.owner),
            )
            .await
            .is_err()
        {
            failed += 1;
        }
        let _ = app.emit("vault-sync-status", ());
    }
    if !personal_pending && failed == 0 {
        let _ = send(&approved_account, "cancel", &id, "").await;
        *slot = None;
    }
    let _ = app.emit("vault-sync-status", ());
    Ok(VaultEnrollmentResult {
        organization_failures: failed,
        personal_pending,
    })
}

#[tauri::command]
pub async fn sync_vault_enrollment_cancel(id: String, approve: bool) -> AccountResult<()> {
    let mut slot = if approve {
        APPROVER.lock().await
    } else {
        RECIPIENT.lock().await
    };
    let session = enrollment(&mut slot, &id)?;
    let account = session.account.clone();
    *slot = None;
    send(&account, "cancel", &id, "").await.map(|_| ())
}

#[cfg(test)]
mod tests {
    use super::*;

    fn session(secret: StaticSecret, recipient: &PublicKey) -> Enrollment {
        Enrollment {
            id: "one request".into(),
            account: AccountView {
                server: "https://sync.example.com/".into(),
                username: "account".into(),
                device_id: "local device".into(),
            },
            secret,
            commitment: commitment(recipient),
            created: Instant::now(),
            peer: None,
        }
    }

    #[test]
    fn claim_refusals_name_their_reason() {
        assert_eq!(
            conflict_reason(br#"{"error":"own_request"}"#),
            "sync_account.link_own_request"
        );
        assert_eq!(
            conflict_reason(br#"{"error":"other_account"}"#),
            "sync_account.link_other_account"
        );
        assert_eq!(
            conflict_reason(br#"{"error":"already_claimed"}"#),
            "sync_account.link_already_claimed"
        );
        assert_eq!(conflict_reason(b"nonsense"), ERROR);
    }

    #[test]
    fn comparison_and_encryption_keys_agree_and_bind_the_request() {
        let receiver_secret = StaticSecret::from([34; 32]);
        let approver_secret = StaticSecret::from([58; 32]);
        let receiver_key = PublicKey::from(&receiver_secret);
        let approver_key = PublicKey::from(&approver_secret);
        let mut receiver = session(receiver_secret, &receiver_key);
        let mut approver = session(approver_secret, &receiver_key);
        approver.account.device_id = "other device".into();

        let (receiver_code, receiver_payload_key) =
            pairing_keys(&receiver, &receiver_key, &approver_key, &approver_key).unwrap();
        let (approver_code, approver_payload_key) =
            pairing_keys(&approver, &receiver_key, &approver_key, &receiver_key).unwrap();
        assert_eq!(receiver_code, approver_code);
        assert_eq!(receiver_code.len(), 6);
        assert_eq!(*receiver_payload_key, *approver_payload_key);

        receiver.id = "other request".into();
        let (_, different) =
            pairing_keys(&receiver, &receiver_key, &approver_key, &approver_key).unwrap();
        assert_ne!(*receiver_payload_key, *different);
        let low_order = PublicKey::from([0; 32]);
        assert!(pairing_keys(&receiver, &receiver_key, &low_order, &low_order).is_err());
    }

    /// The web app receives an approval with its own code (crates/vault-reader):
    /// it must show the code this approver shows and open what it delivers.
    #[test]
    fn the_web_apps_recipient_agrees_with_this_approver() {
        let web = reachercm_vault_reader::enrollment::Recipient::from_secret([34; 32]);
        let receiver_key = PublicKey::from(&StaticSecret::from([34; 32]));
        assert_eq!(web.public_key(), BASE64.encode(receiver_key.as_bytes()));
        assert_eq!(web.commitment(), commitment(&receiver_key));
        let approver_secret = StaticSecret::from([58; 32]);
        let approver_key = PublicKey::from(&approver_secret);
        let approver = session(approver_secret, &receiver_key);
        let (code, key) = pairing_keys(&approver, &receiver_key, &approver_key, &receiver_key).unwrap();
        let sender = BASE64.encode(approver_key.as_bytes());
        let server = "https://sync.example.com/";
        assert_eq!(web.code("one request", server, "account", &sender).unwrap(), code);
        assert_ne!(web.code("one request", server, "someone", &sender).unwrap(), code);

        let nonce = [5u8; 24];
        let mut sealed = nonce.to_vec();
        sealed.extend(
            XChaCha20Poly1305::new_from_slice(&*key)
                .unwrap()
                .encrypt(&XNonce::from(nonce), b"{\"identity\":{}}".as_slice())
                .unwrap(),
        );
        let sealed = BASE64.encode(sealed);
        let payload = web.open("one request", server, "account", &sender, &sealed).unwrap();
        assert_eq!(payload.as_slice(), b"{\"identity\":{}}");
        assert!(web.open("other request", server, "account", &sender, &sealed).is_err());
    }
}
