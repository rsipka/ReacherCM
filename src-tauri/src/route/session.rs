//! Which steps a saved session takes to its server, and the building of a
//! [`Dialer`] from them.
//!
//! The route is read from the stored session, never from the window, so a
//! window cannot send a login into another network. A password manager
//! entry is approved for the session as it goes (see
//! `session_commands::ref_context`): the SSH sessions on its route are part
//! of that, and each is logged in to exactly as it was when checked (`pins`).

use crate::state::{AppState, AuthMethod, RouteStep, SessionConfig, SessionKind};

use super::Dialer;

/// How deep saved SSH sessions may lead through each other's routes.
const MAX_DEPTH: u8 = 6;

/// The steps of a session's own route, to its main address: its "Connect
/// through", or for a session saved before that existed, what it had then
/// (a VNC or SPICE session's SSH session, a WireGuard tunnel). An SSH
/// session's older route (`wireguard_id`, `proxy`, `jump_chain`) is the
/// SSH code's own and is not repeated here.
pub fn own_steps(s: &SessionConfig) -> Vec<RouteStep> {
    if let Some(r) = &s.route {
        return r.clone();
    }
    if s.kind == SessionKind::Ssh {
        return Vec::new();
    }
    if matches!(s.kind, SessionKind::Vnc | SessionKind::Spice) {
        if let Some(v) = s.via_session_id.as_deref().filter(|v| !v.trim().is_empty()) {
            return vec![RouteStep::Ssh { session_id: v.to_string() }];
        }
    }
    s.wireguard_id.iter().filter(|w| !w.trim().is_empty()).map(|id| RouteStep::Wireguard { id: id.clone() }).collect()
}

/// Whether `host:port` is the session's main address, reached by its own
/// route. A server management session's text console is SSH to the same
/// controller on another port; an RDP session's file manager is SFTP to the
/// same machine on its files port.
pub(crate) fn is_main(s: &SessionConfig, host: &str, port: u16) -> bool {
    s.host == host
        && (s.port == port
            || s.kind == SessionKind::Bmc
            || (s.kind == SessionKind::Rdp && port == crate::rdp::options::RdpOptions::files_port(s.rdp.as_ref())))
}

/// The steps a saved session takes to `host:port`: its own route for its
/// main address; for one of its other addresses, that address's own way
/// (a WireGuard tunnel, an SSH session, straight) or else the session's
/// route. None for an address the session does not have.
pub fn steps_for(s: &SessionConfig, host: &str, port: u16) -> Vec<RouteStep> {
    if is_main(s, host, port) {
        return own_steps(s);
    }
    match s.alt_address(host, port) {
        Some(a) => {
            if let Some(wg) = a.via_wireguard.as_deref().filter(|w| !w.is_empty()) {
                vec![RouteStep::Wireguard { id: wg.to_string() }]
            } else if let Some(v) = a.via_session_id.as_deref().filter(|v| !v.is_empty()) {
                vec![RouteStep::Ssh { session_id: v.to_string() }]
            } else if a.direct {
                Vec::new()
            } else {
                own_steps(s)
            }
        }
        None => Vec::new(),
    }
}

/// Steps as they can be used: a WireGuard step only first (its UDP cannot
/// go through a proxy or an SSH hop), no step without a target, no SSH step
/// through `own` (the session the route is on). Proxies tidied.
pub fn tidy(steps: &mut Vec<RouteStep>, own: Option<&str>) {
    let mut i = 0;
    steps.retain(|step| {
        let keep = match step {
            RouteStep::Wireguard { id } => i == 0 && !id.trim().is_empty(),
            RouteStep::Link(l) => i == 0 && !l.server.trim().is_empty() && !l.agent.trim().is_empty(),
            RouteStep::Proxy(p) => !p.host.trim().is_empty() && p.port != 0,
            RouteStep::Ssh { session_id } => !session_id.trim().is_empty() && Some(session_id.as_str()) != own,
            RouteStep::Jump(j) => !j.host.trim().is_empty() && j.port != 0 && !j.username.trim().is_empty(),
        };
        if keep {
            i += 1;
        }
        keep
    });
    for step in steps.iter_mut() {
        match step {
            RouteStep::Proxy(p) => {
                p.host = p.host.trim().to_string();
                p.proxy_type = p.proxy_type.to_ascii_lowercase();
                if p.username.as_deref().is_some_and(|u| u.is_empty()) {
                    p.username = None;
                }
            }
            RouteStep::Jump(j) => {
                j.host = j.host.trim().trim_matches(['[', ']']).to_string();
                j.username = j.username.trim().to_string();
            }
            _ => {}
        }
    }
}

/// The saved SSH sessions on a route, in order, once each.
pub fn ssh_ids(steps: &[RouteStep]) -> Vec<String> {
    let mut out: Vec<String> = Vec::new();
    for step in steps {
        if let RouteStep::Ssh { session_id } = step {
            if !out.contains(session_id) {
                out.push(session_id.clone());
            }
        }
    }
    out
}

/// A route's steps without the proxies' passwords and the typed-in SSH
/// servers' passwords, passphrases and keys, for a window: they are kept by
/// [`keep_secrets`] when saved back.
pub fn without_secrets(steps: &[RouteStep]) -> Vec<RouteStep> {
    steps
        .iter()
        .map(|step| match step {
            RouteStep::Proxy(p) => {
                let mut p = p.clone();
                p.password = None;
                RouteStep::Proxy(p)
            }
            RouteStep::Jump(j) => {
                let mut j = j.clone();
                match &mut j.auth_method {
                    AuthMethod::Password { password, .. } => *password = None,
                    AuthMethod::Key { passphrase, key_content, .. } => {
                        *passphrase = None;
                        *key_content = None;
                    }
                    AuthMethod::Agent { .. } => {}
                }
                RouteStep::Jump(j)
            }
            other => other.clone(),
        })
        .collect()
}

/// A proxy that came back from a window without its password keeps the
/// one `old` has for the same proxy (type, address and user); a typed-in
/// SSH server, the secrets `old` has for the same server and user with the
/// same kind of login.
pub fn keep_secrets(steps: &mut [RouteStep], old: &[RouteStep]) {
    for step in steps.iter_mut() {
        if let RouteStep::Jump(j) = step {
            let was = old.iter().find_map(|o| match o {
                RouteStep::Jump(q) if q.host == j.host && q.port == j.port && q.username == j.username => Some(&q.auth_method),
                _ => None,
            });
            let blank = |v: &Option<String>| v.as_deref().is_none_or(str::is_empty);
            match (&mut j.auth_method, was) {
                (AuthMethod::Password { password, password_ref: None }, Some(AuthMethod::Password { password: old, .. })) if blank(password) => {
                    password.clone_from(old);
                }
                (AuthMethod::Key { passphrase, key_content, passphrase_ref, .. }, Some(AuthMethod::Key { passphrase: old_pass, key_content: old_key, .. })) => {
                    if blank(passphrase) && passphrase_ref.is_none() {
                        passphrase.clone_from(old_pass);
                    }
                    if blank(key_content) {
                        key_content.clone_from(old_key);
                    }
                }
                _ => {}
            }
            continue;
        }
        let RouteStep::Proxy(p) = step else { continue };
        if p.password_ref.is_some() || p.password.as_deref().is_some_and(|x| !x.is_empty()) {
            continue;
        }
        p.password = old.iter().find_map(|o| match o {
            RouteStep::Proxy(q) if q.proxy_type.eq_ignore_ascii_case(&p.proxy_type) && q.host == p.host && q.port == p.port && q.username == p.username => q.password.clone(),
            _ => None,
        });
    }
}

/// The WireGuard tunnel a route starts with, for the window to turn on.
pub fn first_wireguard(steps: &[RouteStep]) -> Option<&str> {
    match steps.first() {
        Some(RouteStep::Wireguard { id }) => Some(id),
        _ => None,
    }
}

/// The saved SSH sessions a session's own route goes through, in order.
pub fn via_ids(s: &SessionConfig) -> Vec<String> {
    let mut out: Vec<String> = Vec::new();
    for step in own_steps(s) {
        if let RouteStep::Ssh { session_id } = step {
            if !out.contains(&session_id) {
                out.push(session_id);
            }
        }
    }
    out
}

/// The password manager slots on a session's route: `route:<step>:proxy`
/// for a proxy's password, `route:<step>:password` or
/// `route:<step>:passphrase` for an SSH server typed into it.
pub fn proxy_slots(s: &SessionConfig) -> Vec<String> {
    let mut out = Vec::new();
    for (i, step) in s.route.iter().flatten().enumerate() {
        match step {
            RouteStep::Proxy(p) if p.password_ref.is_some() => out.push(format!("route:{i}:proxy")),
            RouteStep::Jump(j) => {
                if let Some((field, _)) = crate::ipc::session_commands::auth_ref(&j.auth_method) {
                    out.push(format!("route:{i}:{field}"));
                }
            }
            _ => {}
        }
    }
    out
}

/// The steps for messages: "WireGuard → SOCKS5 proxy:1080 → SSH name".
/// `names` gives the SSH sessions' names; no credentials.
pub fn describe(steps: &[RouteStep], names: &dyn Fn(&str) -> Option<String>) -> Vec<String> {
    steps
        .iter()
        .map(|step| match step {
            RouteStep::Wireguard { id } => format!("WireGuard {id}"),
            RouteStep::Proxy(p) => {
                let at = super::host_port(&p.host, p.port);
                match p.username.as_deref().filter(|u| !u.is_empty()) {
                    Some(u) => format!("{} {u}@{at}", p.proxy_type.to_uppercase()),
                    None => format!("{} {at}", p.proxy_type.to_uppercase()),
                }
            }
            RouteStep::Ssh { session_id } => format!("SSH {}", names(session_id).unwrap_or_else(|| session_id.clone())),
            RouteStep::Jump(j) => format!("SSH {}@{}", j.username, super::host_port(&j.host, j.port)),
            RouteStep::Link(l) => format!("Reacher Link {}", if l.name.is_empty() { &l.agent } else { &l.name }),
        })
        .map(|line| crate::pwmanager::sanitize_display(&line, 200))
        .collect()
}

/// A chain from `steps`. A WireGuard tunnel that is off is left out: the
/// window asked to turn it on first, and the person chose to connect
/// without it. Each SSH session is logged in to as it was checked in
/// `pins` (the session's via sessions read with it); the first one by its
/// own route, the others through the steps before them. `None`: straight.
pub(crate) async fn build(
    app: &tauri::AppHandle,
    state: &AppState,
    steps: &[RouteStep],
    pins: &[SessionConfig],
    depth: u8,
) -> Result<Option<Dialer>, String> {
    if depth > MAX_DEPTH {
        return Err("The SSH sessions on this route lead through each other too deep (or in a circle). Check their Connect through.".into());
    }
    let mut route: Option<Dialer> = None;
    for step in steps {
        match step {
            RouteStep::Wireguard { id } => {
                if crate::wireguard::manager::is_up(id).await {
                    route = Some(Dialer::wireguard(id.clone()));
                } else {
                    tracing::info!("WireGuard tunnel {id} is off; connecting without it");
                }
            }
            RouteStep::Proxy(p) => {
                let mut p = p.clone();
                if let Some(r) = p.password_ref.as_ref() {
                    if !r.trusted {
                        return Err("The proxy's password manager entry is not approved for this session. Connect again from the session list.".into());
                    }
                    p.password = Some(crate::pwmanager::unlock::Destination::proxy(&p).during(crate::pwmanager::resolve_to_string(state, r)).await?);
                }
                route = Some(route.unwrap_or_else(Dialer::direct).proxy(p));
            }
            RouteStep::Ssh { session_id } => {
                let pin = pins.iter().find(|v| v.id == *session_id).map(crate::ipc::session_commands::approval_context);
                let lead = route.take();
                let ssh = crate::ipc::ssh_commands::open_saved_through(app, state, session_id, pin.as_deref(), lead, depth + 1).await?;
                let name = crate::ipc::session_commands::stored_session(state, session_id).await.map(|s| s.name).unwrap_or_else(|_| session_id.clone());
                route = Some(Dialer::ssh(ssh, name));
            }
            RouteStep::Link(l) => {
                route = Some(Dialer::link(l.clone()));
            }
            RouteStep::Jump(j) => {
                let lead = route.take();
                let ssh = crate::ipc::ssh_commands::open_route_jump(app, state, j, lead).await?;
                route = Some(Dialer::ssh(ssh, format!("{}@{}", j.username, super::host_port(&j.host, j.port))));
            }
        }
    }
    Ok(route)
}

/// The route of an item kept in this person's own private store (a
/// database connection, a Kubernetes cluster), built. Its proxies' password
/// manager entries are the person's own, as the item's own password is (see
/// `pwmanager::resolve_own`); the SSH sessions on it, which may sit in a
/// shared vault, are checked as always, each logged in to as it was read in
/// `pins` when given. `None`: straight.
pub(crate) async fn build_own(
    app: &tauri::AppHandle,
    state: &AppState,
    name: &str,
    steps: &[RouteStep],
    pins: &[SessionConfig],
) -> Result<Option<Dialer>, String> {
    if steps.is_empty() {
        return Ok(None);
    }
    let mut steps = steps.to_vec();
    for step in steps.iter_mut() {
        match step {
            RouteStep::Proxy(p) => {
                if let Some(r) = p.password_ref.as_mut() {
                    r.trusted = true;
                }
            }
            RouteStep::Jump(j) => {
                if let Some((_, r)) = crate::ipc::session_commands::auth_ref_mut(&mut j.auth_method) {
                    r.trusted = true;
                }
            }
            _ => {}
        }
    }
    let reason = crate::pwmanager::Reason::Connect(name.to_string());
    let route = crate::pwmanager::with_prompt(app, reason, build(app, state, &steps, pins, 0)).await?;
    if let Some(r) = &route {
        tracing::info!("{name}: through {}", r.describe());
    }
    Ok(route)
}

/// A saved session's route to `host:port`, built; `None` when it goes
/// straight (or no saved session is named). `checked`: the session and its
/// via sessions as the caller already read them to check its password's
/// approval, so the route is built from exactly what was approved; else
/// they are read now.
pub(crate) async fn for_session(
    app: &tauri::AppHandle,
    state: &AppState,
    session_id: Option<&str>,
    host: &str,
    port: u16,
    checked: Option<(&SessionConfig, &[SessionConfig])>,
) -> Result<Option<Dialer>, String> {
    let Some(id) = session_id.filter(|s| !s.is_empty()) else { return Ok(None) };
    let read;
    let (s, vias) = match checked {
        Some((s, vias)) if s.id == id => (s, vias),
        _ => {
            read = crate::ipc::session_commands::stored_session_and_via(state, id).await?;
            (&read.0, read.1.as_slice())
        }
    };
    let steps = steps_for(s, host, port);
    if steps.is_empty() {
        return Ok(None);
    }
    crate::ipc::session_commands::require_trusted_refs(s, vias, &proxy_slots(s))?;
    let reason = crate::pwmanager::Reason::Connect(s.name.clone());
    let route = crate::pwmanager::with_prompt(app, reason, build(app, state, &steps, vias, 0)).await?;
    if let Some(r) = &route {
        tracing::info!("Session {id}: to {} through {}", super::host_port(host, port), r.describe());
    }
    Ok(route)
}

/// [`for_session`] as a port on 127.0.0.1 relaying to `host:to_port` (a
/// client that opens its own connection); the route is looked up for
/// `host:port`, the session's address (SPICE's TLS port differs).
pub(crate) async fn forward_for_session(
    app: &tauri::AppHandle,
    state: &AppState,
    session_id: Option<&str>,
    host: &str,
    port: u16,
    to_port: u16,
    checked: Option<(&SessionConfig, &[SessionConfig])>,
) -> Result<Option<crate::db::conn::Forward>, String> {
    match for_session(app, state, session_id, host, port, checked).await? {
        Some(route) => super::forward(&route, host, to_port).await.map(Some).map_err(|e| e.to_string()),
        None => Ok(None),
    }
}

/// [`for_session`] as a SOCKS5 proxy on 127.0.0.1 (web windows, HTTP
/// clients).
pub(crate) async fn socks_for_session(
    app: &tauri::AppHandle,
    state: &AppState,
    session_id: Option<&str>,
    host: &str,
    port: u16,
    checked: Option<(&SessionConfig, &[SessionConfig])>,
) -> Result<Option<super::Socks>, String> {
    match for_session(app, state, session_id, host, port, checked).await? {
        Some(route) => super::socks(&route).await.map(Some).map_err(|e| e.to_string()),
        None => Ok(None),
    }
}
