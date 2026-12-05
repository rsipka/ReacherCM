//! S3 sessions (see `crate::s3`): connecting a saved one for the file
//! manager, presigned links, and the certificates it trusts. The access key
//! is the session's user name, the secret key its password.

use super::*;

/// What the window is told to ask when a connect needs the user.
const SECRET_NEEDED: &str = "S3_SECRET_NEEDED";
const LOGIN_REFUSED: &str = "S3_LOGIN_REFUSED:";
const UNTRUSTED_CERT: &str = "S3_UNTRUSTED_CERT:";

#[derive(serde::Serialize)]
#[serde(rename_all = "camelCase")]
pub struct S3Opened {
    /// Where the file manager opens: `/`, or `/bucket`.
    pub home: String,
}

/// Connect a saved S3 session under the connection id `id`. `secret`,
/// typed in for this connect, wins over the saved one. Fails with
/// `S3_SECRET_NEEDED` when there is none, `S3_LOGIN_REFUSED:<why>` when the
/// store refused the keys, and `S3_UNTRUSTED_CERT:<fingerprint>` for a
/// certificate neither the system nor the session trusts.
#[tauri::command]
#[tracing::instrument(skip(state, app, secret))]
pub async fn s3_connect(
    state: State<'_, AppState>,
    app: tauri::AppHandle,
    id: String,
    session_id: String,
    secret: Option<String>,
    reservation: Option<uuid::Uuid>,
) -> Result<S3Opened, String> {
    // Saved secrets come from the window as handles (see `secret_handles`).
    let mut secret = secret;
    crate::secret_handles::resolve_opt(&mut secret)?;
    let key = crate::ipc::connect_attempt::ConnectKind::S3.key(&id);
    let attempt = state.pending_connects.start(&key, reservation)?;
    let (conn, opened) = attempt.run(async {
        let (stored, vias) = crate::ipc::session_commands::stored_session_and_via(&state, &session_id).await?;
        if stored.kind != crate::state::SessionKind::S3 {
            return Err("Not an S3 session".into());
        }
        let opts = stored.s3.clone().unwrap_or_default();
        let secret = match secret.filter(|p| !p.is_empty()) {
            Some(p) => p,
            None => match &stored.auth_method {
                AuthMethod::Password { password_ref: Some(_), .. } => {
                    require_trusted_refs(&stored, &vias, &["password".to_string()])?;
                    let reason = crate::pwmanager::Reason::Connect(stored.name.clone());
                    let entry = desktop_ref(&stored)?;
                    crate::pwmanager::with_prompt(&app, reason, crate::pwmanager::resolve_to_string(&state, entry)).await?
                }
                AuthMethod::Password { password: own, .. } => own.clone().unwrap_or_default(),
                _ => String::new(),
            },
        };
        if secret.is_empty() {
            return Err(SECRET_NEEDED.into());
        }
        // Through the session's route (a WireGuard tunnel the window turned
        // on, proxies, SSH sessions), by a local SOCKS5 proxy.
        let route = crate::route::session::socks_for_session(&app, &state, Some(&session_id), &stored.host, stored.port, Some((&stored, &vias))).await?;
        let socks = route.as_ref().map(|s| s.port);
        let params = crate::s3::Params {
            host: stored.host.clone(),
            port: stored.port,
            http: opts.http,
            region: opts.region.clone(),
            path_style: opts.path_style,
            bucket: opts.bucket.clone(),
            access_key: stored.username.clone(),
            secret_key: secret,
            trusted: opts.certs.clone(),
            socks,
        };
        let fail = |e: crate::s3::S3Error| match e {
            crate::s3::S3Error::UntrustedCert(fp) => format!("{UNTRUSTED_CERT}{fp}"),
            crate::s3::S3Error::Login(m) => format!("{LOGIN_REFUSED}{m}"),
            other => other.to_string(),
        };
        let conn = crate::s3::S3Conn::new(&params).map_err(fail)?.keep_route(route);
        conn.check().await.map_err(fail)?;
        tracing::info!("S3 session {} connected", stored.name);
        let home = conn.home();
        Ok((conn, S3Opened { home }))
    }).await?;
    attempt.complete(|| state.s3_manager.insert(id, conn))?;
    Ok(opened)
}

/// Close an S3 session, and stop its transfers.
#[tauri::command]
pub async fn s3_disconnect(state: State<'_, AppState>, connection_id: String) -> Result<(), String> {
    state.pending_connects.cancel(&crate::ipc::connect_attempt::ConnectKind::S3.key(&connection_id));
    crate::ipc::sftp_commands::cancel_transfers_on(&state, &connection_id);
    state.s3_manager.remove(&connection_id);
    Ok(())
}

/// A link that downloads the object at `path` (`/bucket/key`) without
/// keys, for `expires` seconds (at most 7 days, S3's limit).
#[tauri::command]
pub async fn s3_presign(state: State<'_, AppState>, connection_id: String, path: String, expires: u32) -> Result<String, String> {
    let conn = state.s3_manager.get(&connection_id).ok_or("The S3 session is closed; reconnect it")?;
    let (bucket, key) = crate::s3::split(&path);
    let bucket = bucket.filter(|_| !key.is_empty()).ok_or("A link is for a file inside a bucket")?;
    Ok(conn.presign(&bucket, &key, expires.clamp(1, 7 * 24 * 3600)))
}

/// Trust a certificate for an S3 session, by the fingerprint the failed
/// connect reported and the user agreed to.
#[tauri::command]
#[tracing::instrument(skip(state))]
pub async fn s3_session_cert_trust(state: State<'_, AppState>, session_id: String, fingerprint: String) -> Result<(), String> {
    super::ftp::trust_session_cert(&state, &session_id, &fingerprint, "s3").await
}
