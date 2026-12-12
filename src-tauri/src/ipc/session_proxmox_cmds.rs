//! Proxmox sessions (see `crate::proxmox`): connecting a saved one with
//! its API token or user login, the console login, the certificates it
//! trusts, and what its pages show and do. Every page command takes the
//! connection id the tab connected under.

use super::*;
use crate::proxmox::{client::full_user, model, Auth, Client, Opened, Product, ProxmoxConn, ProxmoxError, UserLogin};

/// What the window is told to ask when a connect needs the user.
const PASSWORD_NEEDED: &str = "PVE_PASSWORD_NEEDED";
const TFA_NEEDED: &str = "PVE_TFA_NEEDED";
const CONSOLE_LOGIN: &str = "PVE_CONSOLE_LOGIN";
const UNTRUSTED_CERT: &str = "PVE_UNTRUSTED_CERT:";
const LOGIN_REFUSED: &str = "PVE_LOGIN_REFUSED:";

pub(crate) fn err(e: ProxmoxError) -> String {
    match e {
        ProxmoxError::UntrustedCert(fp) => format!("{UNTRUSTED_CERT}{fp}"),
        ProxmoxError::PasswordNeeded => PASSWORD_NEEDED.into(),
        ProxmoxError::TfaNeeded => TFA_NEEDED.into(),
        ProxmoxError::ConsoleLoginNeeded => CONSOLE_LOGIN.into(),
        ProxmoxError::Login(m) => format!("{LOGIN_REFUSED}{m}"),
        other => other.to_string(),
    }
}

fn conn(state: &AppState, id: &str) -> Result<std::sync::Arc<ProxmoxConn>, String> {
    state.proxmox_manager.get(id).ok_or_else(|| "The Proxmox session is closed; reconnect it".to_string())
}

async fn stored_proxmox(state: &AppState, session_id: &str) -> Result<crate::state::SessionConfig, String> {
    let stored = stored_session(state, session_id).await?;
    if stored.kind != crate::state::SessionKind::Proxmox {
        return Err("Not a Proxmox session".into());
    }
    Ok(stored)
}

/// The user login's password: typed in now, else the saved one (from a
/// password manager when it is kept there). Empty: none.
async fn password_for(state: &AppState, app: &tauri::AppHandle, stored: &crate::state::SessionConfig, typed: Option<String>) -> Result<String, String> {
    if let Some(p) = typed.filter(|p| !p.is_empty()) {
        return Ok(p);
    }
    Ok(match &stored.auth_method {
        AuthMethod::Password { password_ref: Some(_), .. } => {
            require_trusted_refs(stored, &[], &["password".to_string()])?;
            let reason = crate::pwmanager::Reason::Connect(stored.name.clone());
            let entry = desktop_ref(stored)?;
            crate::pwmanager::with_prompt(app, reason, crate::pwmanager::resolve_to_string(state, entry)).await?
        }
        AuthMethod::Password { password: own, .. } => own.clone().unwrap_or_default(),
        _ => String::new(),
    })
}

/// The session's client: through its route ("Connect through": a
/// WireGuard tunnel the webview turned on, proxies, SSH sessions) when it
/// has one, by a local SOCKS5 proxy into it for the API and the route
/// itself for the consoles; kept while the session is open.
async fn client_for(
    app: &tauri::AppHandle,
    state: &AppState,
    stored: &crate::state::SessionConfig,
    vias: &[crate::state::SessionConfig],
) -> Result<Client, String> {
    let opts = stored.proxmox.clone().unwrap_or_default();
    let mut params = crate::proxmox::Params {
        host: stored.host.clone(),
        port: stored.port,
        product: Product::for_port(stored.port),
        trusted: opts.certs,
        route: None,
    };
    if let Some(dialer) = crate::route::session::for_session(app, state, Some(&stored.id), &stored.host, stored.port, Some((stored, vias))).await? {
        let socks = crate::route::socks(&dialer).await.map_err(|e| e.to_string())?;
        params.route = Some(crate::proxmox::client::Route { dialer, socks });
    }
    Client::new(params).map_err(err)
}

/// Connect a saved Proxmox session under the connection id `id`: with its
/// API token when it has one, else its user login (`password` typed in now
/// wins over the saved one; `otp` is the second factor). Fails with
/// `PVE_PASSWORD_NEEDED`, `PVE_TFA_NEEDED`, `PVE_LOGIN_REFUSED:<message>` or
/// `PVE_UNTRUSTED_CERT:<fingerprint>` when the user has to answer.
#[tauri::command]
#[tracing::instrument(skip(state, app, password, otp))]
pub async fn proxmox_connect(
    state: State<'_, AppState>,
    app: tauri::AppHandle,
    id: String,
    session_id: String,
    password: Option<String>,
    otp: Option<String>,
    reservation: Option<uuid::Uuid>,
) -> Result<Opened, String> {
    // Saved secrets come from the window as handles (see `secret_handles`).
    let mut password = password;
    crate::secret_handles::resolve_opt(&mut password)?;
    let key = crate::ipc::connect_attempt::ConnectKind::Proxmox.key(&id);
    let attempt = state.pending_connects.start(&key, reservation)?;
    let (conn, opened) = attempt.run(async {
        let stored = stored_proxmox(&state, &session_id).await?;
        let (stored, vias) = crate::ipc::session_commands::stored_session_and_via(&state, &stored.id).await?;
        let opts = stored.proxmox.clone().unwrap_or_default();
        let client = client_for(&app, &state, &stored, &vias).await?;
        let (auth, user) = match opts.token() {
            Some((token_id, secret)) => {
                if !crate::proxmox::valid_token_id(token_id) {
                    return Err("The API token id looks like user@realm!name".into());
                }
                (Auth::Token { header: client.product.token_header(token_id, secret) }, token_id.to_string())
            }
            None => {
                let password = password_for(&state, &app, &stored, password).await?;
                let user = full_user(&stored.username, opts.realm());
                let ticket = client.ticket_login(&UserLogin { user: user.clone(), password, otp }).await.map_err(err)?;
                let user = ticket.user.clone();
                (Auth::Ticket(ticket), user)
            }
        };
        let conn = ProxmoxConn::open(client, session_id, auth, user).await.map_err(err)?;
        tracing::info!("Proxmox session {} connected ({:?} {})", stored.name, conn.client.product, conn.version.as_deref().unwrap_or("?"));
        let conn_info = conn.opened().await;
        Ok((conn, conn_info))
    }).await?;
    attempt.complete(|| state.proxmox_manager.insert(id, conn))?;
    Ok(opened)
}

/// Whether the consoles can open now: the connection has a user login.
#[tauri::command]
pub async fn proxmox_console_ready(state: State<'_, AppState>, connection_id: String) -> Result<bool, String> {
    Ok(conn(&state, &connection_id)?.client.console_ticket().await.is_some())
}

/// The user login the consoles need, for a connection made with an API
/// token: the session's user and realm, `password` typed in now or the
/// saved one, `otp` the second factor. Fails as `proxmox_connect` does.
#[tauri::command]
#[tracing::instrument(skip(state, app, password, otp))]
pub async fn proxmox_console_login(
    state: State<'_, AppState>,
    app: tauri::AppHandle,
    connection_id: String,
    password: Option<String>,
    otp: Option<String>,
) -> Result<(), String> {
    // Saved secrets come from the window as handles (see `secret_handles`).
    let mut password = password;
    crate::secret_handles::resolve_opt(&mut password)?;
    let c = conn(&state, &connection_id)?;
    let stored = stored_proxmox(&state, &c.session_id).await?;
    if stored.username.trim().is_empty() {
        return Err("The consoles need a user login: add the user name to the session".into());
    }
    let opts = stored.proxmox.clone().unwrap_or_default();
    let password = password_for(&state, &app, &stored, password).await?;
    let user = full_user(&stored.username, opts.realm());
    let ticket = c.client.ticket_login(&UserLogin { user, password, otp }).await.map_err(err)?;
    c.client.set_console(ticket).await;
    Ok(())
}

#[tauri::command]
pub async fn proxmox_disconnect(state: State<'_, AppState>, connection_id: String) -> Result<(), String> {
    state.pending_connects.cancel(&crate::ipc::connect_attempt::ConnectKind::Proxmox.key(&connection_id));
    state.proxmox_manager.remove(&connection_id);
    Ok(())
}

/// Trust a certificate for a Proxmox session, by the fingerprint the failed
/// connect reported and the user agreed to.
#[tauri::command]
#[tracing::instrument(skip(state))]
pub async fn proxmox_session_cert_trust(state: State<'_, AppState>, session_id: String, fingerprint: String) -> Result<(), String> {
    super::ftp::trust_session_cert(&state, &session_id, &fingerprint, "proxmox").await
}

#[tauri::command]
pub async fn proxmox_overview(state: State<'_, AppState>, connection_id: String) -> Result<model::Overview, String> {
    conn(&state, &connection_id)?.overview().await.map_err(err)
}

#[tauri::command]
pub async fn proxmox_resources(state: State<'_, AppState>, connection_id: String) -> Result<Vec<model::Resource>, String> {
    conn(&state, &connection_id)?.resources().await.map_err(err)
}

#[tauri::command]
pub async fn proxmox_guest(state: State<'_, AppState>, connection_id: String, node: String, kind: String, vmid: u32) -> Result<model::GuestDetail, String> {
    conn(&state, &connection_id)?.guest(&node, &kind, vmid).await.map_err(err)
}

/// A guest's power button (`start`, `shutdown`, `stop`, `reboot`, `reset`,
/// `suspend`, `resume`); the task it started.
#[tauri::command]
#[tracing::instrument(skip(state))]
pub async fn proxmox_guest_action(state: State<'_, AppState>, connection_id: String, node: String, kind: String, vmid: u32, action: String) -> Result<String, String> {
    conn(&state, &connection_id)?.guest_action(&node, &kind, vmid, &action).await.map_err(err)
}

#[tauri::command]
#[tracing::instrument(skip(state, description))]
#[allow(clippy::too_many_arguments)]
pub async fn proxmox_snapshot_create(
    state: State<'_, AppState>,
    connection_id: String,
    node: String,
    kind: String,
    vmid: u32,
    name: String,
    description: String,
    vmstate: bool,
) -> Result<String, String> {
    conn(&state, &connection_id)?.snapshot_create(&node, &kind, vmid, &name, &description, vmstate).await.map_err(err)
}

#[tauri::command]
#[tracing::instrument(skip(state))]
pub async fn proxmox_snapshot_rollback(state: State<'_, AppState>, connection_id: String, node: String, kind: String, vmid: u32, name: String) -> Result<String, String> {
    conn(&state, &connection_id)?.snapshot_rollback(&node, &kind, vmid, &name).await.map_err(err)
}

#[tauri::command]
#[tracing::instrument(skip(state))]
pub async fn proxmox_snapshot_delete(state: State<'_, AppState>, connection_id: String, node: String, kind: String, vmid: u32, name: String) -> Result<String, String> {
    conn(&state, &connection_id)?.snapshot_delete(&node, &kind, vmid, &name).await.map_err(err)
}

/// Restart (`reboot`) or shut down (`shutdown`) a node.
#[tauri::command]
#[tracing::instrument(skip(state))]
pub async fn proxmox_node_action(state: State<'_, AppState>, connection_id: String, node: String, command: String) -> Result<(), String> {
    conn(&state, &connection_id)?.node_action(&node, &command).await.map_err(err)
}

#[tauri::command]
pub async fn proxmox_tasks(state: State<'_, AppState>, connection_id: String) -> Result<Vec<model::Task>, String> {
    conn(&state, &connection_id)?.tasks().await.map_err(err)
}

#[tauri::command]
pub async fn proxmox_task_log(state: State<'_, AppState>, connection_id: String, node: String, upid: String, start: u64) -> Result<model::TaskLog, String> {
    conn(&state, &connection_id)?.task_log(&node, &upid, start).await.map_err(err)
}

#[tauri::command]
#[tracing::instrument(skip(state))]
pub async fn proxmox_task_stop(state: State<'_, AppState>, connection_id: String, node: String, upid: String) -> Result<(), String> {
    conn(&state, &connection_id)?.task_stop(&node, &upid).await.map_err(err)
}

/// The open connection a console tab of `session_id` goes through.
pub(crate) fn console_conn(state: &AppState, session_id: &str) -> Result<std::sync::Arc<ProxmoxConn>, String> {
    state
        .proxmox_manager
        .for_session(session_id)
        .ok_or_else(|| "Open the Proxmox session's tab first; its consoles go through it".to_string())
}

/* ---- A Backup Server's pages ---- */

#[tauri::command]
#[tracing::instrument(skip(state))]
pub async fn proxmox_pbs_overview(state: State<'_, AppState>, connection_id: String) -> Result<crate::proxmox::pbs::PbsOverview, String> {
    conn(&state, &connection_id)?.pbs_overview().await.map_err(err)
}

#[tauri::command]
#[tracing::instrument(skip(state))]
pub async fn proxmox_pbs_namespaces(state: State<'_, AppState>, connection_id: String, store: String) -> Result<Vec<String>, String> {
    conn(&state, &connection_id)?.pbs_namespaces(&store).await.map_err(err)
}

#[tauri::command]
#[tracing::instrument(skip(state))]
pub async fn proxmox_pbs_groups(state: State<'_, AppState>, connection_id: String, store: String, ns: String) -> Result<Vec<crate::proxmox::pbs::BackupGroup>, String> {
    conn(&state, &connection_id)?.pbs_groups(&store, &ns).await.map_err(err)
}

#[tauri::command]
#[tracing::instrument(skip(state))]
pub async fn proxmox_pbs_snapshots(state: State<'_, AppState>, connection_id: String, store: String, ns: String, kind: String, id: String) -> Result<Vec<crate::proxmox::pbs::BackupSnapshot>, String> {
    conn(&state, &connection_id)?.pbs_snapshots(&store, &ns, &kind, &id).await.map_err(err)
}

#[tauri::command]
#[tracing::instrument(skip(state))]
pub async fn proxmox_pbs_gc(state: State<'_, AppState>, connection_id: String, store: String) -> Result<String, String> {
    conn(&state, &connection_id)?.pbs_gc(&store).await.map_err(err)
}

/// Verify a datastore (no `kind`), or one backup.
#[tauri::command]
#[tracing::instrument(skip(state))]
#[allow(clippy::too_many_arguments)]
pub async fn proxmox_pbs_verify(state: State<'_, AppState>, connection_id: String, store: String, ns: String, kind: Option<String>, id: Option<String>, time: Option<u64>) -> Result<String, String> {
    let backup = match (kind.as_deref(), id.as_deref(), time) {
        (Some(k), Some(i), Some(t)) => Some((k, i, t)),
        (None, None, None) => None,
        _ => return Err("Name the whole backup to verify".into()),
    };
    conn(&state, &connection_id)?.pbs_verify(&store, &ns, backup).await.map_err(err)
}

#[tauri::command]
#[tracing::instrument(skip(state))]
#[allow(clippy::too_many_arguments)]
pub async fn proxmox_pbs_protect(state: State<'_, AppState>, connection_id: String, store: String, ns: String, kind: String, id: String, time: u64, protected: bool) -> Result<(), String> {
    conn(&state, &connection_id)?.pbs_protect(&store, &ns, &kind, &id, time, protected).await.map_err(err)
}

#[tauri::command]
#[tracing::instrument(skip(state))]
#[allow(clippy::too_many_arguments)]
pub async fn proxmox_pbs_forget(state: State<'_, AppState>, connection_id: String, store: String, ns: String, kind: String, id: String, time: u64) -> Result<(), String> {
    conn(&state, &connection_id)?.pbs_forget(&store, &ns, &kind, &id, time).await.map_err(err)
}

/// Preview (`dry_run`) or run a prune of one backup group.
#[tauri::command]
#[tracing::instrument(skip(state))]
#[allow(clippy::too_many_arguments)]
pub async fn proxmox_pbs_prune_group(state: State<'_, AppState>, connection_id: String, store: String, ns: String, kind: String, id: String, keep: crate::proxmox::pbs::KeepOptions, dry_run: bool) -> Result<Vec<crate::proxmox::pbs::PruneItem>, String> {
    conn(&state, &connection_id)?.pbs_prune_group(&store, &ns, &kind, &id, &keep, dry_run).await.map_err(err)
}

/// Prune a datastore or namespace; its task.
#[tauri::command]
#[tracing::instrument(skip(state))]
pub async fn proxmox_pbs_prune_store(state: State<'_, AppState>, connection_id: String, store: String, ns: String, keep: crate::proxmox::pbs::KeepOptions) -> Result<String, String> {
    conn(&state, &connection_id)?.pbs_prune_store(&store, &ns, &keep).await.map_err(err)
}

#[tauri::command]
#[tracing::instrument(skip(state))]
pub async fn proxmox_pbs_jobs(state: State<'_, AppState>, connection_id: String) -> Result<Vec<crate::proxmox::pbs::PbsJob>, String> {
    conn(&state, &connection_id)?.pbs_jobs().await.map_err(err)
}

#[tauri::command]
#[tracing::instrument(skip(state))]
pub async fn proxmox_pbs_run_job(state: State<'_, AppState>, connection_id: String, kind: String, id: String) -> Result<String, String> {
    conn(&state, &connection_id)?.pbs_run_job(&kind, &id).await.map_err(err)
}
