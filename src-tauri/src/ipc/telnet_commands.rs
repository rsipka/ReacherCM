//! The Telnet surface the terminal calls; see [`crate::telnet`].

use crate::state::AppState;
use crate::telnet::TelnetConnectParams;

/// Connect, then stream output as `telnet-data-{id}` events until
/// `telnet-exit-{id}`. Returns once the connection is up, or why it is not.
#[tauri::command]
pub async fn telnet_connect(
    state: tauri::State<'_, AppState>,
    app_handle: tauri::AppHandle,
    params: TelnetConnectParams,
    session_id: Option<String>,
    reservation: Option<uuid::Uuid>,
) -> Result<(), String> {
    // Saved secrets come from the window as handles (see `secret_handles`).
    let mut params = params;
    crate::secret_handles::resolve_opt(&mut params.password)?;
    let key = crate::ipc::connect_attempt::ConnectKind::Telnet.key(&params.id);
    let attempt = state.pending_connects.start(&key, reservation)?;
    let (params, stream) = attempt.run(open(&state, &app_handle, params, session_id.as_deref())).await?;
    let mut manager = state.telnet_manager.lock().await;
    attempt.complete(|| manager.start(app_handle, params, stream))
}

async fn open(
    state: &AppState,
    app_handle: &tauri::AppHandle,
    mut params: TelnetConnectParams,
    session_id: Option<&str>,
) -> Result<(TelnetConnectParams, crate::telnet::Stream), String> {
    // A Proxmox text console: through the session's open connection.
    if let Some(target) = params.proxmox.clone() {
        if session_id != Some(target.session_id.as_str()) {
            return Err("This console is not the session's".into());
        }
        let conn = crate::ipc::session_commands::proxmox::console_conn(state, &target.session_id)?;
        let link = conn.term(&target).await.map_err(|e| e.to_string())?;
        params.options.mode = crate::telnet::protocol::TelnetMode::Proxmox;
        params.username = None;
        params.password = None;
        params.password_ref = None;
        params.wireguard = None;
        tracing::info!("Proxmox console {}: {} {} {:?}", params.id, target.node, target.kind, target.vmid);
        return Ok((params, Box::new(link)));
    }
    if params.options.mode == crate::telnet::protocol::TelnetMode::Proxmox {
        return Err("Not a Proxmox console".into());
    }
    // A password held by a password manager, fetched now. The entry is the
    // stored session's, approved by the connecting person for this device
    // (see `session_commands::require_trusted_refs`); the reference sent
    // here only says to use it.
    let mut checked = None;
    if params.password_ref.take().is_some() {
        let (stored, vias) = crate::ipc::session_commands::stored_session_for_desktop(
            state,
            session_id,
            crate::state::SessionKind::Telnet,
            &params.host,
            params.port,
            None,
            None,
        )
        .await?;
        let reason = crate::pwmanager::Reason::Connect(stored.name.clone());
        let entry = crate::ipc::session_commands::desktop_ref(&stored)?;
        params.password = Some(
            crate::pwmanager::with_prompt(
                app_handle,
                reason,
                crate::pwmanager::resolve_to_string(state, entry),
            )
            .await
            .inspect_err(|e| tracing::warn!("Telnet {}: {e}", params.id))?,
        );
        checked = Some((stored, vias));
    }
    tracing::info!(
        "Telnet {}: connecting to {}:{}",
        params.id,
        params.host,
        params.port
    );
    // The saved session's route ("Connect through": a WireGuard tunnel the
    // window turned on, proxies, SSH sessions), as stored; never one the
    // window names.
    let checked = checked.as_ref().map(|(s, v)| (s, v.as_slice()));
    let route = crate::route::session::for_session(app_handle, state, session_id, &params.host, params.port, checked).await?;
    let stream: crate::telnet::Stream = match route {
        Some(route) => {
            let (host, port) = (params.host.clone(), params.port);
            let dialed = tokio::time::timeout(std::time::Duration::from_secs(30), route.dial(&host, port))
                .await
                .map_err(|_| format!("{host}:{port} did not answer through {}", route.describe()))?
                .map_err(|e| format!("Could not connect to {host}:{port} through {}: {e}", route.describe()))?;
            Box::new(dialed)
        }
        None => crate::telnet::open(&params.host, params.port, None).await?,
    };
    Ok((params, stream))
}

#[tauri::command]
pub async fn telnet_send(
    state: tauri::State<'_, AppState>,
    id: String,
    data: Vec<u8>,
) -> Result<(), String> {
    // A ZMODEM transfer holds the line.
    if crate::zmodem::intercept_input(&id, &data) {
        return Ok(());
    }
    crate::history::input(&id, &data);
    state.telnet_manager.lock().await.send(&id, data)
}

#[tauri::command]
pub async fn telnet_resize(
    state: tauri::State<'_, AppState>,
    id: String,
    cols: u16,
    rows: u16,
) -> Result<(), String> {
    state.telnet_manager.lock().await.resize(&id, cols, rows)
}

#[tauri::command]
pub async fn telnet_disconnect(
    state: tauri::State<'_, AppState>,
    id: String,
) -> Result<(), String> {
    state.pending_connects.cancel(&crate::ipc::connect_attempt::ConnectKind::Telnet.key(&id));
    state.telnet_manager.lock().await.close(&id);
    Ok(())
}
