//! FTP sessions: connecting one for the file manager, and the certificates
//! it trusts (see `crate::ftp`). Only `ftp.certs` of a record is changed
//! here; every other field is written back as stored.

use super::*;

/// What the window is told to ask when a connect needs the user.
const PASSWORD_NEEDED: &str = "FTP_PASSWORD_NEEDED";
const UNTRUSTED_CERT: &str = "FTP_UNTRUSTED_CERT:";

#[derive(serde::Serialize)]
#[serde(rename_all = "camelCase")]
pub struct FtpOpened {
    /// The folder the login starts in.
    pub home: String,
}

/// Reserve an attempt so closing the tab can cancel it before it starts.
#[tauri::command]
pub fn ftp_prepare_connect(state: State<'_, AppState>, id: String, reservation: uuid::Uuid) {
    state.ftp_connects.reserve(&id, reservation);
}

/// Connect a saved FTP session under the connection id `id`. The address,
/// login and certificates are the stored session's; `password`, typed in
/// for this connect, wins over the saved one. Fails with `FTP_PASSWORD_NEEDED`
/// when there is none, and `FTP_UNTRUSTED_CERT:<fingerprint>` for a
/// certificate neither the system nor the session trusts.
#[tauri::command]
#[tracing::instrument(skip(state, app, password))]
pub async fn ftp_connect(
    state: State<'_, AppState>,
    app: tauri::AppHandle,
    id: String,
    session_id: String,
    password: Option<String>,
    reservation: Option<uuid::Uuid>,
) -> Result<FtpOpened, String> {
    // Saved secrets come from the window as handles (see `secret_handles`).
    let mut password = password;
    crate::secret_handles::resolve_opt(&mut password)?;
    let attempt = state.ftp_connects.start(&id, reservation)?;
    let conn = attempt.run(open_ftp(&state, &app, &session_id, password)).await?;
    let home = conn.home.clone();
    attempt.complete(|| state.ftp_manager.insert(id, conn))?;
    Ok(FtpOpened { home })
}

async fn open_ftp(
    state: &AppState,
    app: &tauri::AppHandle,
    session_id: &str,
    password: Option<String>,
) -> Result<crate::ftp::FtpConn, String> {
    let (stored, vias) = crate::ipc::session_commands::stored_session_and_via(state, session_id).await?;
    if stored.kind != crate::state::SessionKind::Ftp {
        return Err("Not an FTP session".into());
    }
    let opts = stored.ftp.clone().unwrap_or_default();
    let anonymous = stored.username.trim().is_empty() || stored.username.eq_ignore_ascii_case("anonymous");
    let password = match password.filter(|p| !p.is_empty()) {
        Some(p) => p,
        None => match &stored.auth_method {
            AuthMethod::Password { password_ref: Some(_), .. } => {
                require_trusted_refs(&stored, &vias, &["password".to_string()])?;
                let reason = crate::pwmanager::Reason::Connect(stored.name.clone());
                let entry = desktop_ref(&stored)?;
                crate::pwmanager::with_prompt(app, reason, crate::pwmanager::resolve_to_string(state, entry)).await?
            }
            AuthMethod::Password { password: own, .. } => own.clone().unwrap_or_default(),
            _ => String::new(),
        },
    };
    if password.is_empty() && !anonymous {
        return Err(PASSWORD_NEEDED.into());
    }
    let params = crate::ftp::Params {
        host: stored.host.clone(),
        port: stored.port,
        username: stored.username.clone(),
        password,
        security: crate::ftp::Security::parse(opts.tls.as_deref()),
        trusted: opts.certs.clone(),
        route: None,
        tunnel: None,
    };
    // Through the session's route (a WireGuard tunnel the webview turned
    // on, kept on while the session is open; proxies; SSH sessions).
    let mut params = params;
    if let Some(route) = crate::route::session::for_session(app, state, Some(session_id), &stored.host, stored.port, Some((&stored, &vias))).await? {
        params.tunnel = route.hold().await.map(std::sync::Arc::new);
        params.route = Some(route);
    }
    let conn = crate::ftp::FtpConn::open(params).await.map_err(|e| match e {
        crate::ftp::FtpError::Tls { untrusted: Some(fp), .. } => format!("{UNTRUSTED_CERT}{fp}"),
        other => other.to_string(),
    })?;
    tracing::info!("FTP session {} connected", stored.name);
    Ok(conn)
}

/// Cancel FTP login or close an open session and stop its transfers.
#[tauri::command]
pub async fn ftp_disconnect(state: State<'_, AppState>, connection_id: String) -> Result<(), String> {
    state.ftp_connects.cancel(&connection_id);
    crate::ipc::sftp_commands::cancel_transfers_on(&state, &connection_id);
    if let Some(conn) = state.ftp_manager.remove(&connection_id) {
        conn.close().await;
    }
    Ok(())
}

/// Trust a certificate for an FTP session, by the fingerprint the failed
/// connect reported and the user agreed to. At most 16 are kept.
#[tauri::command]
#[tracing::instrument(skip(state))]
pub async fn ftp_session_cert_trust(
    state: State<'_, AppState>,
    session_id: String,
    fingerprint: String,
) -> Result<(), String> {
    trust_session_cert(&state, &session_id, &fingerprint, "ftp").await
}

/// Trust a certificate for a VNC session, by the fingerprint its failed
/// connect reported (`crate::vnc::UNTRUSTED_CERT`) and the user agreed to.
/// At most 16 are kept.
#[tauri::command]
#[tracing::instrument(skip(state))]
pub async fn vnc_session_cert_trust(
    state: State<'_, AppState>,
    session_id: String,
    fingerprint: String,
) -> Result<(), String> {
    trust_session_cert(&state, &session_id, &fingerprint, "vnc").await
}

/// Add a certificate fingerprint to `<kind>.certs` of a stored session of
/// that kind (`ftp`, `bmc`), keeping the newest 16.
pub(super) async fn trust_session_cert(state: &AppState, session_id: &str, fingerprint: &str, kind: &str) -> Result<(), String> {
    let valid = fingerprint.len() == 95 && fingerprint.split(':').all(|b| b.len() == 2 && b.bytes().all(|c| c.is_ascii_hexdigit()));
    if !valid {
        return Err("Not a SHA-256 fingerprint".into());
    }
    let fp = fingerprint.to_ascii_uppercase();
    edit_session_options(state, session_id, kind, |opts| {
        let mut certs: Vec<String> = opts.get("certs").and_then(|v| serde_json::from_value(v.clone()).ok()).unwrap_or_default();
        certs.retain(|c| !c.eq_ignore_ascii_case(&fp));
        certs.push(fp);
        let extra = certs.len().saturating_sub(16);
        certs.drain(..extra);
        opts.insert("certs".into(), serde_json::to_value(&certs).map_err(|e| e.to_string())?);
        Ok(())
    })
    .await
}

/// Set one field of a session's own options (`kind`'s object), or with
/// `null` remove it, in place in the stored session.
pub(super) async fn set_session_option(state: &AppState, session_id: &str, kind: &str, field: &str, value: serde_json::Value) -> Result<(), String> {
    edit_session_options(state, session_id, kind, |opts| {
        if value.is_null() {
            opts.remove(field);
        } else {
            opts.insert(field.into(), value);
        }
        Ok(())
    })
    .await
}

/// Change a `kind` session's own options object in place (made when it
/// has none) and store the session again.
async fn edit_session_options(
    state: &AppState,
    session_id: &str,
    kind: &str,
    edit: impl FnOnce(&mut serde_json::Map<String, serde_json::Value>) -> Result<(), String>,
) -> Result<(), String> {
    let manager = state.vault_manager.lock().await;
    if manager.is_locked() {
        return Err("Vault is locked".to_string());
    }
    let loc = locate_session(&manager, session_id).await.ok_or_else(|| format!("Session not found: {session_id}"))?;
    let plaintext = manager.read_secret(&loc.vault_id, &loc.secret_id).await.map_err(|e| e.to_string())?;
    use secrecy::ExposeSecret;
    let mut value: serde_json::Value =
        serde_json::from_slice(plaintext.expose_secret()).map_err(|e| format!("Invalid session data: {e}"))?;
    let Some(obj) = value.as_object_mut() else { return Err(format!("Invalid session data: {session_id}")) };
    if obj.get("kind").and_then(|k| k.as_str()) != Some(kind) {
        return Err(format!("Not a {kind} session"));
    }
    let opts = obj.entry(kind).or_insert_with(|| serde_json::json!({}));
    if opts.is_null() {
        *opts = serde_json::json!({});
    }
    let Some(opts) = opts.as_object_mut() else { return Err(format!("Invalid session data: {session_id}")) };
    edit(opts)?;
    let json = serde_json::to_vec(&value).map_err(|e| e.to_string())?;
    manager
        .update_secret(&loc.vault_id, &loc.secret_id, SecretBox::new(Box::new(json)))
        .await
        .map_err(|e| e.to_string())
}

#[cfg(test)]
mod cancellation_tests {
    use crate::ftp::{FtpConn, Params, Security};
    use crate::ipc::connect_attempt::PendingConnections;
    use std::time::Duration;
    use tokio::io::{AsyncBufReadExt, AsyncReadExt, AsyncWriteExt, BufReader};
    use tokio::net::TcpListener;
    use tokio::time::timeout;
    use uuid::Uuid;

    #[test]
    fn closing_before_connect_prevents_start_and_a_new_attempt_can_retry() {
        let pending = PendingConnections::default();
        let old = Uuid::new_v4();
        pending.reserve("ftp", old);
        assert!(pending.cancel("ftp"));
        assert!(pending.start("ftp", Some(old)).is_err());

        let retry = Uuid::new_v4();
        pending.reserve("ftp", retry);
        assert!(pending.start("ftp", Some(old)).is_err());
        let attempt = pending.start("ftp", Some(retry)).unwrap();
        assert!(pending.cancel("ftp"));
        assert!(attempt.complete(|| panic!("cancelled attempt registered")).is_err());
    }

    #[tokio::test]
    async fn closing_ftp_and_ftps_tabs_drops_stalled_control_sockets() {
        for security in [Security::None, Security::Explicit, Security::Implicit] {
            let listener = TcpListener::bind("127.0.0.1:0").await.unwrap();
            let params = Params {
                host: "127.0.0.1".into(),
                port: listener.local_addr().unwrap().port(),
                username: "test".into(),
                password: String::new(),
                security,
                trusted: Vec::new(),
                route: None,
                tunnel: None,
            };
            let pending = PendingConnections::default();
            let attempt = pending.start("ftp", None).unwrap();
            let opening = attempt.run(async { FtpConn::open(params).await.map_err(|e| e.to_string()) });
            let server = async {
                let (socket, _) = listener.accept().await.unwrap();
                let mut socket = BufReader::new(socket);
                if security == Security::Implicit {
                    assert_eq!(socket.read_u8().await.unwrap(), 22); // TLS handshake record
                } else {
                    socket.write_all(b"220 Ready\r\n").await.unwrap();
                    let mut line = String::new();
                    socket.read_line(&mut line).await.unwrap();
                    assert_eq!(line, if security == Security::Explicit { "AUTH TLS\r\n" } else { "USER test\r\n" });
                }
                // Withhold the reply. Cancellation should close the socket
                // without waiting for the server or the FTP reply timeout.
                assert!(pending.cancel("ftp"));
                socket.read_to_end(&mut Vec::new()).await.unwrap();
            };
            let (result, ()) = timeout(Duration::from_secs(5), async { tokio::join!(opening, server) }).await.unwrap();
            assert!(matches!(result, Err(error) if error == "Connection cancelled"));
        }
    }
}
