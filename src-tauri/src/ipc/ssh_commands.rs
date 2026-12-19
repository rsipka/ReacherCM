use crate::pwmanager::unlock::{Destination, Role};
use crate::state::{AppState, AuthMethod};
use crate::ssh::client::{AuthParams, ConnectionInfo, HeadlessConnection, JumpHostParams, KeySource, SshManager, exec_on_connection_with_exit_code_timeout};
use crate::plugin::hooks;
use crate::ssh::userauth::AgentKey;
use crate::state::SessionConfig;

/// Parameters for a jump host received from the frontend.
#[derive(Debug, Clone, serde::Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct JumpHostConnectParams {
    pub host: String,
    pub port: u16,
    pub username: String,
    pub auth_method: String,
    pub agent_key: Option<crate::ssh::userauth::AgentKey>,
    pub password: Option<String>,
    pub key_path: Option<String>,
    pub key_passphrase: Option<String>,
    /// An imported key, instead of a path. See `ssh_key_import`.
    pub key_id: Option<String>,
    /// Use the saved session's password manager entry for this hop's
    /// password; wins over `password`. Only a signal: the entry itself is
    /// read from the stored session (see `ssh_connect`). Sent as
    /// `passwordRef` (`password_ref` is accepted too).
    #[serde(default, alias = "password_ref")]
    pub password_ref: Option<crate::pwmanager::SecretRef>,
    /// The same for the key passphrase; wins over `key_passphrase`. Sent as
    /// `keyPassphraseRef` (or `key_passphrase_ref`).
    #[serde(default, alias = "key_passphrase_ref")]
    pub key_passphrase_ref: Option<crate::pwmanager::SecretRef>,
}

/// The login is wiped from memory when the connect is done with it.
impl Drop for JumpHostConnectParams {
    fn drop(&mut self) {
        zeroize::Zeroize::zeroize(&mut self.password);
        zeroize::Zeroize::zeroize(&mut self.key_passphrase);
    }
}

impl JumpHostConnectParams {
    /// Saved secrets come from the window as handles (see `secret_handles`).
    pub fn resolve_handles(&mut self) -> Result<(), String> {
        crate::secret_handles::resolve_opt(&mut self.password)?;
        crate::secret_handles::resolve_opt(&mut self.key_passphrase)
    }
}

/// Which secret of a login a password manager reference stands in for, if
/// the login method uses one: the session slot's field name (see
/// `session_commands::ref_slots`).
fn ref_field(auth_method: &str, has_password_ref: bool, has_passphrase_ref: bool) -> Option<&'static str> {
    match auth_method {
        "password" if has_password_ref => Some("password"),
        "key" if has_passphrase_ref => Some("passphrase"),
        _ => None,
    }
}

/// The slots of the saved session whose password manager entries this
/// connect asks for. The references the webview sends say only that:
/// which entry is used, and where it goes, is read from the stored session.
pub(crate) fn wanted_slots(
    auth_method: &str,
    has_password_ref: bool,
    has_passphrase_ref: bool,
    jump_chain: Option<&[JumpHostConnectParams]>,
    proxy: Option<&crate::state::ProxyConfig>,
) -> Vec<String> {
    let mut out: Vec<String> = ref_field(auth_method, has_password_ref, has_passphrase_ref).map(String::from).into_iter().collect();
    let jumps = jump_chain.unwrap_or_default();
    for (i, j) in jumps.iter().enumerate() {
        if let Some(field) = ref_field(&j.auth_method, j.password_ref.is_some(), j.key_passphrase_ref.is_some()) {
            out.push(format!("jump:{i}:{field}"));
        }
    }
    // The proxy is used only without jump hosts.
    if jumps.is_empty() && proxy.is_some_and(|p| p.password_ref.is_some()) {
        out.push("proxy".to_string());
    }
    out
}

/// Where a proxy goes, without its credentials.
fn proxy_endpoint(p: &crate::state::ProxyConfig) -> (&str, &str, u16, Option<&str>) {
    (p.proxy_type.as_str(), p.host.as_str(), p.port, p.username.as_deref().filter(|u| !u.is_empty()))
}

/// The connect must go where the saved session goes for its password
/// manager entries to be sent: the same server, user, jump hosts and proxy.
/// Their approvals were given for exactly that (`approval_context`).
/// The SSH login of an RDP session's file manager: its user, behind its
/// domain as Windows OpenSSH takes it (`DOMAIN\\user`) unless the user name
/// already names one. Mirrors `rdpFilesUsername` in src/lib/sessions/rdp-files.ts.
pub(crate) fn rdp_files_username(s: &crate::state::SessionConfig) -> String {
    let user = s.username.trim();
    match s.domain.as_deref().map(str::trim).filter(|d| !d.is_empty()) {
        Some(domain) if !user.contains(['\\', '@']) => format!("{domain}\\{user}"),
        _ => user.to_string(),
    }
}

const STALE_PIN: &str = "The saved SSH agent key changed. Reopen the session before reconnecting.";

fn session_pin(s: &SessionConfig) -> Option<&AgentKey> {
    s.auth_method.agent_key().or_else(|| s.ssh_options.as_ref()?.agent_key.as_ref())
}

// A tab can predate the pin entirely. Always compare against the current
// login, even when the cached method is a password or a private key.
fn check_target_pin(
    auth: &AuthParams,
    submitted: Option<&AgentKey>,
    current: Option<&AgentKey>,
    deployment_key_test: bool,
) -> Result<(), String> {
    // Deployment verifies the new vault key alone, without agent fallback.
    if deployment_key_test && !auth.allow_agent && submitted.is_none()
        && matches!(auth.key.as_ref().map(|k| &k.source), Some(KeySource::Material(_)))
    {
        return Ok(());
    }
    if submitted != current || (current.is_some() && (!auth.allow_agent || auth.key.is_some())) {
        return Err(STALE_PIN.into());
    }
    Ok(())
}

// Even a deployment test has to authenticate every hop as currently saved.
fn check_jump_pins(
    jumps: &[JumpHostConnectParams],
    route: Option<&SessionConfig>,
    via: bool,
) -> Result<(), String> {
    let mut expected = Vec::new();
    if let Some(s) = route {
        for j in s.jump_chain.iter().flatten() {
            expected.push((&j.host, j.port, &j.username, j.auth_method.agent_key()));
        }
        if via {
            expected.push((&s.host, s.port, &s.username, session_pin(s)));
        }
    }
    if expected.iter().any(|j| j.3.is_some()) || jumps.iter().any(|j| j.agent_key.is_some()) {
        let actual = jumps.iter().map(|j| (&j.host, j.port, &j.username, j.agent_key.as_ref()));
        if !actual.eq(expected) {
            return Err(STALE_PIN.into());
        }
    }
    Ok(())
}

pub(crate) fn check_matches_session(
    stored: &crate::state::SessionConfig,
    via: Option<&crate::state::SessionConfig>,
    host: &str,
    port: u16,
    username: &str,
    jump_chain: Option<&[JumpHostConnectParams]>,
    proxy: Option<&crate::state::ProxyConfig>,
) -> Result<(), String> {
    let jumps: Vec<(&str, u16, &str)> =
        jump_chain.unwrap_or_default().iter().map(|j| (j.host.as_str(), j.port, j.username.as_str())).collect();
    let stored_jumps: Vec<(&str, u16, &str)> =
        stored.jump_chain.iter().flatten().map(|j| (j.host.as_str(), j.port, j.username.as_str())).collect();
    // The main address goes the session's way; another of its addresses
    // goes that way too, straight when it is marked direct, or through the
    // saved SSH session it names (`via`, as stored now).
    let other = stored.host != host || stored.port != port;
    let (addr_ok, straight, through) = if other {
        match stored.alt_address(host, port) {
            // Through a WireGuard tunnel: straight, inside the tunnel.
            Some(a) => (true, a.direct || a.via_wireguard.is_some(), a.via_session_id.as_deref()),
            None => (false, false, None),
        }
    } else {
        (true, false, None)
    };
    let route_ok = if let Some(via_id) = through {
        match via.filter(|v| v.id == via_id && v.kind == crate::state::SessionKind::Ssh) {
            Some(v) => {
                let mut want: Vec<(&str, u16, &str)> =
                    v.jump_chain.iter().flatten().map(|j| (j.host.as_str(), j.port, j.username.as_str())).collect();
                want.push((v.host.as_str(), v.port, v.username.as_str()));
                jumps == want && proxy.is_none()
            }
            None => false,
        }
    } else if straight {
        jumps.is_empty() && proxy.is_none()
    } else {
        jumps == stored_jumps && proxy.map(proxy_endpoint) == stored.proxy.as_ref().map(proxy_endpoint)
    };
    // An RDP session's file manager (session menu > Open file manager) logs
    // in over SFTP to the same host, at its files port, as the same user:
    // its password goes to the machine it is saved for, and nowhere else.
    if stored.kind == crate::state::SessionKind::Rdp {
        let same = stored.host == host
            && port == crate::rdp::options::RdpOptions::files_port(stored.rdp.as_ref())
            && rdp_files_username(stored) == username
            && jumps.is_empty()
            && proxy.is_none();
        return if same {
            Ok(())
        } else {
            Err(format!(
                "This connection does not match the saved session '{}', so its password manager entries are not used. Reload the session list and connect again.",
                stored.name
            ))
        };
    }
    // A server management session's text console logs in over SSH to the
    // same controller, as the same user, at whatever port its SSH is on.
    if stored.kind == crate::state::SessionKind::Bmc {
        let same = stored.host == host && stored.username == username && jumps.is_empty() && proxy.is_none();
        return if same {
            Ok(())
        } else {
            Err(format!(
                "This connection does not match the saved session '{}', so its password manager entries are not used. Reload the session list and connect again.",
                stored.name
            ))
        };
    }
    let same = stored.kind == crate::state::SessionKind::Ssh && addr_ok && stored.username == username && route_ok;
    if same {
        Ok(())
    } else {
        Err(format!(
            "This connection does not match the saved session '{}', so its password manager entries are not used. Reload the session list and connect again.",
            stored.name
        ))
    }
}

/// The reference in one slot of the stored session.
fn stored_ref<'a>(stored: &'a crate::state::SessionConfig, slot: &str) -> Result<&'a crate::pwmanager::SecretRef, String> {
    crate::ipc::session_commands::ref_at(stored, slot).ok_or_else(|| {
        format!("The saved session '{}' has no password manager entry for this login any more. Reload the session list and connect again.", stored.name)
    })
}

/// Resolve only the requested slots after the route has been checked against
/// the saved session. Bind each approval to the endpoint receiving that read.
pub(crate) async fn resolve_route_entries<'a, F: std::future::Future<Output = Result<String, String>>>(
    stored: &'a SessionConfig,
    target: Option<(&str, Destination)>,
    jumps: &mut [JumpHostConnectParams],
    proxy: Option<&mut crate::state::ProxyConfig>,
    resolve: impl Fn(&'a crate::pwmanager::SecretRef) -> F,
) -> Result<Option<String>, String> {
    let secret = match target {
        Some((field, dest)) => Some(dest.during(resolve(stored_ref(stored, field)?)).await?),
        None => None,
    };
    for (i, j) in jumps.iter_mut().enumerate() {
        if let Some(field) = ref_field(&j.auth_method, j.password_ref.is_some(), j.key_passphrase_ref.is_some()) {
            let entry = stored_ref(stored, &format!("jump:{i}:{field}"))?;
            let value = Destination::ssh(Role::Jump, &j.host, j.port, &j.username)
                .during(resolve(entry)).await?;
            if field == "password" { j.password = Some(value) } else { j.key_passphrase = Some(value) }
        }
    }
    if let Some(p) = proxy {
        p.password = Some(Destination::proxy(p).during(resolve(stored_ref(stored, "proxy")?)).await?);
    }
    Ok(secret)
}

/// What a login may try, and nothing else. A key session offers its key, a
/// password session its password, an agent session the agent's keys. The
/// agent's keys are offered to a key session only when the user turned that
/// on for it (`try_agent_keys`).
///
/// Every refused offer counts against the server: OpenSSH's MaxAuthTries
/// (6) and PerSourcePenalties, fail2ban and firewalls block the address
/// after a few, and every key offered tells the server who you are. Offering
/// all the agent's keys behind a refused session key was guessing, and it
/// also hid a session whose own key no longer worked (it then failed on a
/// phone, which has no agent).
pub(crate) fn build_auth(
    auth_method: &str,
    password: Option<String>,
    key_source: Option<KeySource>,
    key_passphrase: Option<String>,
    try_agent_keys: bool,
) -> Result<AuthParams, String> {
    let mut auth = AuthParams::default();
    auth.allow_agent = auth_method == "agent";
    match auth_method {
        "password" => {
            auth.password = Some(password.ok_or("Password required for password auth")?);
        }
        "key" => {
            auth.key = Some(crate::ssh::client::KeyAuth {
                source: key_source
                    .ok_or("Key auth needs either a key file or an imported key")?,
                passphrase: key_passphrase,
            });
            auth.allow_agent = try_agent_keys;
        }
        "agent" => {}
        _ => return Err(format!("Unknown auth method: {}", auth_method)),
    }
    Ok(auth)
}

/// Work out where a key comes from. An imported key wins over a path: it is
/// the one the user picked most recently, and it is the one that works on a
/// machine with no key files.
pub(crate) async fn resolve_key_source(
    state: &AppState,
    key_id: Option<String>,
    key_path: Option<String>,
) -> Result<(Option<KeySource>, Option<String>), String> {
    if let Some(id) = key_id.filter(|i| !i.is_empty()) {
        let resolved = crate::ipc::sshkey_commands::resolve(state, &id).await?;
        return Ok((
            Some(KeySource::Material(resolved.private_key)),
            resolved.passphrase,
        ));
    }
    Ok((
        key_path
            .map(|p| p.trim().to_string())
            .filter(|p| !p.is_empty())
            .map(KeySource::Path),
        None,
    ))
}

/// Only an SSH session can carry a route: an RDP or VNC session's host and
/// login are not an SSH server's.
pub(crate) fn require_ssh_session(s: &crate::state::SessionConfig) -> Result<(), String> {
    if s.kind == crate::state::SessionKind::Ssh {
        Ok(())
    } else {
        Err(format!("'{}' is not an SSH session, so nothing can go through it. Choose an SSH session to go through.", s.name))
    }
}

/// Who a login is for, to ask for a password that is not saved.
struct LoginFor<'a> {
    role: Role,
    app: &'a tauri::AppHandle,
    host: &'a str,
    port: u16,
    username: &'a str,
}

async fn auth_for(state: &AppState, method: &AuthMethod, try_agent_keys: bool, who: LoginFor<'_>) -> Result<AuthParams, String> {
    use crate::ssh::prompt::{ask, Field, Kind};
    // A password or passphrase held by a password manager, fetched now.
    let method = Destination::ssh(who.role, who.host, who.port, who.username)
        .during(crate::pwmanager::fill_auth_method(state, method)).await?;
    match &method {
        AuthMethod::Password { password, .. } => {
            // Not saving a password is the safer choice. Ask for it, as a
            // terminal tab does, instead of failing with "Password required"
            // and a Try again that could never work.
            let password = match password.clone().filter(|p| !p.is_empty()) {
                Some(p) => p,
                None => ask(
                    Some(who.app),
                    who.host,
                    who.port,
                    Kind::Password,
                    &format!("Password for {}@{}", who.username, who.host),
                    "",
                    vec![Field { text: "Password".into(), echo: false }],
                )
                .await
                .and_then(|a| a.into_iter().next())
                .filter(|p| !p.is_empty())
                .ok_or("No password was given")?,
            };
            build_auth("password", Some(password), None, None, false)
        }
        AuthMethod::Key { path, passphrase, key_content, key_id, .. } => {
            let (source, stored) = match key_content.clone().filter(|k| !k.trim().is_empty()) {
                Some(k) => (Some(KeySource::Material(k)), None),
                None => resolve_key_source(state, key_id.clone(), path.clone()).await?,
            };
            build_auth("key", None, source, passphrase.clone().filter(|p| !p.is_empty()).or(stored), try_agent_keys)
        }
        AuthMethod::Agent { .. } => build_auth("agent", None, None, None, false),
    }
}

/// Authenticate with a saved session for services that only need SSH channels.
/// A route pin, when supplied by the caller, must match before any login.
pub(crate) async fn open_saved_headless(
    app: &tauri::AppHandle,
    state: &AppState,
    session_id: &str,
    pin: Option<&str>,
) -> Result<HeadlessConnection, String> {
    open_saved_through(app, state, session_id, pin, None, 0).await
}

/// [`open_saved_headless`], as a step of another session's route (see
/// `crate::route`): with `lead`, the server is reached through the steps
/// before it, and the session's own route (its Connect through, jump
/// hosts, proxy and WireGuard tunnel) is not used; without, it is.
/// `depth` counts the SSH sessions led through so far.
pub(crate) fn open_saved_through<'a>(
    app: &'a tauri::AppHandle,
    state: &'a AppState,
    session_id: &'a str,
    pin: Option<&'a str>,
    lead: Option<crate::route::Dialer>,
    depth: u8,
) -> std::pin::Pin<Box<dyn std::future::Future<Output = Result<HeadlessConnection, String>> + Send + 'a>> {
    Box::pin(async move {
    let (mut s, vias) = crate::ipc::session_commands::stored_session_and_via(state, session_id).await?;
    require_ssh_session(&s)?;
    if pin.is_some_and(|p| p != crate::ipc::session_commands::approval_context(&s)) {
        return Err(format!("The SSH session '{}' changed while connecting. Connect again.", s.name));
    }
    // Only the approvals of the person connecting count (stored_session
    // has checked their signatures).
    s.ssh_options = s.ssh_options.map(|o| o.effective());
    // Through the steps before it: its own route is not used, nor its
    // entries.
    let own_route = lead.is_none();
    if !own_route {
        s.jump_chain = None;
        s.proxy = None;
        s.route = None;
        s.wireguard_id = None;
    }
    // The same for its password manager entries: each must be one
    // this person approved for this session as it is. The error says
    // which, for the session list to ask.
    crate::ipc::session_commands::require_trusted_refs(&s, &vias, &crate::ipc::session_commands::slots_in_use(&s))?;
    // Every entry of the session, its jump hosts and its proxy in one
    // operation: a password manager passphrase that must be asked
    // for is asked once (or not at all, inside a connect that already
    // has it).
    let trust = Some(crate::ssh::session_hostkeys::SessionTrust::new(s.id.clone(), s.host_keys.clone().unwrap_or_default()));
    let reason = crate::pwmanager::Reason::Connect(s.name.clone());
    let routed = s.route.is_some();
    let (auth, jumps, proxy, lead) = crate::pwmanager::with_prompt(app, reason, async {
        let role = if depth == 0 { Role::Target } else { Role::Jump };
        let who = LoginFor { app, role, host: &s.host, port: s.port, username: &s.username };
        let auth = auth_for(state, &s.auth_method, s.try_agent_keys.unwrap_or(false), who).await?;
        let mut jumps = Vec::new();
        for j in s.jump_chain.clone().unwrap_or_default() {
            let mut opts: crate::ssh::client::HopOptions = crate::ssh::sshconf::session::login_plan(s.ssh_options.as_ref(), &j.host, j.port, &j.username, true, j.auth_method.agent_key()).into();
            opts.trust = trust.clone();
            let who = LoginFor { app, role: Role::Jump, host: &j.host, port: j.port, username: &j.username };
            let auth = auth_for(state, &j.auth_method, false, who).await?;
            jumps.push(JumpHostParams { auth, host: j.host, port: j.port, username: j.username, opts });
        }
        // Its own route ("Connect through") leads to it, or to its first
        // jump host; the proxy is used only without either.
        let mut lead = lead;
        let mut proxy = None;
        if let Some(route) = s.route.as_deref() {
            lead = crate::route::session::build(app, state, route, &vias, depth).await?;
        } else if jumps.is_empty() {
            proxy = s.proxy.clone();
            crate::pwmanager::fill_proxy(state, &mut proxy).await?;
        }
        Ok::<_, String>((auth, jumps, proxy, lead))
    })
    .await?;
    let mut opts: crate::ssh::client::HopOptions = crate::ssh::sshconf::session::login_plan(s.ssh_options.as_ref(), &s.host, s.port, &s.username, false, s.auth_method.agent_key()).into();
    opts.trust = trust;
    let mut jumps = jumps;
    match jumps.first_mut() {
        Some(j) => j.opts.lead = lead,
        None => opts.lead = lead,
    }
    // Through the session's WireGuard tunnel when it is up; a background
    // connection never turns one on by itself.
    if let (Some(wg), false) = (s.wireguard_id.clone(), routed) {
        if !crate::wireguard::manager::is_up(&wg).await {
            return Err(format!("SSH to {}: its WireGuard tunnel is off. Connect to the session first.", s.name));
        }
        match jumps.first_mut() {
            Some(j) => j.opts.wireguard = Some(wg),
            None => opts.wireguard = Some(wg),
        }
    }
    SshManager::open_headless(&s.host, s.port, &s.username, auth, jumps, proxy, app.clone(), opts)
        .await
        .map_err(|e| format!("SSH to {}: {e}", s.name))
    })
}

/// An SSH server typed into a route ([`crate::state::RouteStep::Jump`]),
/// logged in to as a step of that route: through `lead` (the steps before
/// it) or straight. Its password manager entries must already be approved
/// (`trusted`): the route's owner checked them as its own slots. Its host
/// key is checked against this device's own list.
pub(crate) async fn open_route_jump(
    app: &tauri::AppHandle,
    state: &AppState,
    j: &crate::state::RouteJump,
    lead: Option<crate::route::Dialer>,
) -> Result<HeadlessConnection, String> {
    let who = LoginFor { app, role: Role::Jump, host: &j.host, port: j.port, username: &j.username };
    let auth = auth_for(state, &j.auth_method, false, who).await?;
    let mut opts: crate::ssh::client::HopOptions = crate::ssh::sshconf::session::login_plan(None, &j.host, j.port, &j.username, true, j.auth_method.agent_key()).into();
    opts.lead = lead;
    SshManager::open_headless(&j.host, j.port, &j.username, auth, Vec::new(), None, app.clone(), opts)
        .await
        .map_err(|e| format!("SSH to {}@{}: {e}", j.username, crate::route::host_port(&j.host, j.port)))
}

/// The WireGuard profile a saved session reaches `host:port` through: an
/// other address's own, else the session's for its main address.
pub(crate) fn wireguard_route<'a>(s: &'a crate::state::SessionConfig, host: &str, port: u16) -> Option<&'a str> {
    // A server management session's text console and an RDP session's file
    // manager are SSH to the same machine on another port.
    if crate::route::session::is_main(s, host, port) {
        // Its route's tunnel, when it has a route ("Connect through").
        if let Some(route) = s.route.as_deref() {
            return crate::route::session::first_wireguard(route);
        }
        return s.wireguard_id.as_deref();
    }
    s.alt_address(host, port).and_then(|a| a.via_wireguard.as_deref())
}

/// Reserve an attempt before either connect or disconnect can reach the backend.
#[tauri::command]
pub async fn ssh_prepare_connect(state: tauri::State<'_, AppState>, id: String) -> Result<(), String> {
    state.ssh_manager.lock().await.reserve_connect(&id)
}

#[tauri::command]
#[expect(clippy::too_many_arguments, reason = "a Tauri command takes each argument from the frontend's invoke by name")]
pub async fn ssh_connect(
    app: tauri::AppHandle,
    state: tauri::State<'_, AppState>,
    id: String,
    host: String,
    port: u16,
    username: String,
    auth_method: String,
    agent_key: Option<AgentKey>,
    one_off_credential_id: Option<String>,
    deployment_key_test: Option<bool>,
    deployment_immurok_key: Option<String>,
    password: Option<String>,
    key_path: Option<String>,
    key_passphrase: Option<String>,
    key_id: Option<String>,
    cols: u16,
    rows: u16,
    jump_chain: Option<Vec<JumpHostConnectParams>>,
    proxy: Option<crate::state::ProxyConfig>,
    shell: Option<String>,
    inject_colors: Option<bool>,
    show_login_message: Option<bool>,
    session_log: Option<crate::ssh::session_log::SessionLogConfig>,
    try_agent_keys: Option<bool>,
    ssh_options: Option<crate::ssh::sshconf::session::SshOptions>,
    password_ref: Option<crate::pwmanager::SecretRef>,
    key_passphrase_ref: Option<crate::pwmanager::SecretRef>,
    session_id: Option<String>,
    tmux: Option<crate::ssh::tmux::TmuxStart>,
    x11_desktop: Option<crate::ssh::x11_desktop::X11Desktop>,
    terminal: Option<crate::ssh::terminal::TerminalOptions>,
    wireguard: Option<String>,
    prepared: Option<bool>,
) -> Result<String, String> {
    let cancel = state.ssh_manager.lock().await.begin_connect(&id, prepared.unwrap_or(false))?;
    let mut connlog = None;
    // Keep the handshake future on the heap for Tauri's small main-thread stack.
    let attempt = Box::pin(async {
        // Only the approvals of the person connecting count: a session synced
        // from a vault others can write to cannot approve its own commands.
        // Keep the tab's original pin even if password manager approvals
        // below require reloading the saved routing options.
        // For hardware deployment the public line being installed is the
        // only source of the verification fingerprint. Never use a cached pin.
        let hardware_test = deployment_immurok_key.as_deref().map(crate::ssh::immurok::deployment_pin).transpose()?;
        if hardware_test.is_some() && (deployment_key_test != Some(true) || auth_method != "agent"
            || one_off_credential_id.is_some() || agent_key.is_some() || ssh_options.as_ref().is_some_and(|o| o.agent_key.is_some()))
        {
            return Err("Invalid Immurok verification login".into());
        }
        let submitted_pin = hardware_test.as_ref().or(agent_key.as_ref()).or_else(|| ssh_options.as_ref()?.agent_key.as_ref());
        let mut ssh_options = ssh_options.as_ref().map(|o| o.effective());
        // X11 Desktop: the channel starts the desktop, never a shell or tmux.
        let tmux = if x11_desktop.is_some() { None } else { tmux };
        let shell = match &x11_desktop {
            Some(d) => Some(d.launcher()?),
            None => shell,
        };
        // Nothing is typed into the user's shell unless the caller asks for it
        // (Settings → Appearance): a caller that does not say gets no setup. The
        // login message is shown unless asked otherwise.
        // tmux: the channel runs the tmux start script instead of the login
        // shell (which becomes the shell of a new tmux window). Nothing is
        // typed into it: the init would land in a tmux window, again on
        // every reattach.
        // Ask mode: the shell stays as it is until the picker answers, once
        // logged in (see `ssh::tmux::Ask`); so does a name to settle
        // between the old and the current one (`TmuxStart::legacy`).
        let tmux_ask = tmux.as_ref().filter(|t| t.ask || t.legacy.is_some()).map(|t| crate::ssh::tmux::Ask {
            id: id.clone(),
            start: t.clone(),
            shell: shell.clone(),
            app: app.clone(),
            host: host.clone(),
            port,
        });
        let shell = match &tmux {
            Some(t) if !t.ask && t.legacy.is_none() => Some(crate::ssh::tmux::start_command(t, shell.as_deref())?),
            _ => shell,
        };
        let mut login = crate::ssh::client::LoginOptions {
            inject_colors: inject_colors.unwrap_or(false) && tmux.is_none() && x11_desktop.is_none(),
            show_login_message: show_login_message.unwrap_or(true),
            log: session_log,
            log_secrets: Vec::new(),
            tmux_ask,
            terminal: terminal.and_then(|t| t.tidy()).unwrap_or_default(),
        };
        tracing::info!(
            "ssh_connect IPC: id={}, host={}, port={}, user={}, auth_method='{}', has_key_path={}, has_password={}, has_passphrase={}, has_password_ref={}, has_passphrase_ref={}, has_proxy={}, has_jump={}",
            id, host, port, username, auth_method,
            key_path.as_deref().map(|p| !p.is_empty()).unwrap_or(false),
            password.as_deref().map(|p| !p.is_empty()).unwrap_or(false),
            key_passphrase.as_deref().map(|p| !p.is_empty()).unwrap_or(false),
            password_ref.is_some(),
            key_passphrase_ref.is_some(),
            proxy.is_some(),
            jump_chain.as_ref().map(|c| c.len()).unwrap_or(0),
        );
        // Secrets held by a password manager are fetched now, for the target,
        // every jump host and the proxy, before anything connects. The proxy is
        // used only without a jump chain.
        //
        // Which entries, and where they may go, come from the saved session as
        // stored, not from this call: the references sent here only say "use
        // the session's entry". The connect must match the session, and each
        // entry must be one the connecting person approved for it; otherwise
        // the error says which, for the session list to ask (see
        // `session_commands::require_trusted_refs`).
        let mut password = password;
        let mut key_passphrase = key_passphrase;
        let mut jump_chain = jump_chain;
        let mut proxy = proxy;
        // Saved secrets come from the window as handles (see `secret_handles`).
        crate::secret_handles::resolve_opt(&mut password)?;
        crate::secret_handles::resolve_opt(&mut key_passphrase)?;
        for hop in jump_chain.iter_mut().flatten() {
            hop.resolve_handles()?;
        }
        if let Some(p) = &mut proxy {
            crate::secret_handles::Secrets::resolve_secrets(p)?;
        }
        let wanted = wanted_slots(&auth_method, password_ref.is_some(), key_passphrase_ref.is_some(), jump_chain.as_deref(), proxy.as_ref());
        if !wanted.is_empty() {
            let sid = crate::ipc::session_commands::require_session_id(session_id.as_deref())?;
            let (stored, vias) = crate::ipc::session_commands::stored_session_and_via(&state, sid).await?;
            // An address that goes through another saved session: that
            // session's route as stored now. Its hops' password manager
            // entries are that session's, not this one's, so none are used.
            let through = stored.alt_address(&host, port).and_then(|a| a.via_session_id.clone()).filter(|_| stored.host != host || stored.port != port);
            let via = match &through {
                Some(v) => {
                    if wanted.iter().any(|s| s.starts_with("jump:")) {
                        return Err(format!("'{}' goes through another saved session here, whose password manager entries are not used for it. Save the jump host's password in that session, or use a key or the agent.", stored.name));
                    }
                    Some(crate::ipc::session_commands::stored_session(&state, v).await?)
                }
                None => None,
            };
            check_matches_session(&stored, via.as_ref(), &host, port, &username, jump_chain.as_deref(), proxy.as_ref())?;
            crate::ipc::session_commands::require_trusted_refs(&stored, &vias, &wanted)?;
            // The ssh_config settings decide where the login really goes
            // (HostName, ProxyJump): the stored session's, which the approvals
            // were given for.
            ssh_options = stored.ssh_options.as_ref().map(|o| {
                let mut options = o.effective();
                options.agent_key = submitted_pin.cloned();
                options
            });
            // One operation: if the manager's passphrase must be asked for, it
            // is asked once for all of these, not once per entry.
            let reason = crate::pwmanager::Reason::Connect(stored.name.clone());
            let field = ref_field(&auth_method, password_ref.is_some(), key_passphrase_ref.is_some());
            let target = field.map(|f| (f, Destination::ssh(Role::Target, &host, port, &username)));
            let secret = crate::pwmanager::with_prompt(&app, reason, resolve_route_entries(
                &stored, target, jump_chain.as_deref_mut().unwrap_or_default(),
                proxy.as_mut().filter(|_| wanted.iter().any(|s| s == "proxy")),
                |entry| crate::pwmanager::resolve_to_string(&state, entry),
            )).await?;
            if let Some(field) = field {
                if field == "password" { password = secret } else { key_passphrase = secret }
            }
        }
        if let Some(t) = &tmux {
            tracing::info!("ssh_connect: in tmux session '{}'", t.name);
        } else if let Some(s) = shell.as_deref().map(str::trim).filter(|s| !s.is_empty()) {
            tracing::info!("ssh_connect: per-session login shell override = '{}'", s);
        }
        // A key stored in the vault brings its own passphrase; one typed into the
        // connect dialog still wins, so a saved passphrase that went stale can be
        // corrected without editing the key.
        let (key_source, stored_passphrase) =
            resolve_key_source(&state, key_id, key_path).await?;
        let key_passphrase = key_passphrase.filter(|p| !p.is_empty()).or(stored_passphrase);
        if login.log.as_ref().is_some_and(|log| log.mask_secrets) {
            login.log_secrets.extend(password.iter().chain(key_passphrase.iter()).cloned());
        }
        let auth = build_auth(&auth_method, password, key_source, key_passphrase, try_agent_keys.unwrap_or(false))?;

        // Establish the connection WITHOUT holding the global ssh_manager lock. The
        // handshake/auth/shell setup can take up to the connect timeout (longer if a
        // host hangs); holding the lock across it would block ssh_send / ssh_resize /
        // ssh_disconnect on every other live connection. We lock only afterwards,
        // briefly, to register the finished connection (a single HashMap insert).
        // ssh_config settings for the target: resolved here, before connecting.
        let mut target_opts: crate::ssh::client::HopOptions =
            crate::ssh::sshconf::session::login_plan(ssh_options.as_ref(), &host, port, &username, false, submitted_pin).into();
        // Applies to direct and jump routes, including standalone jump tests
        // with no saved session ID.
        if deployment_key_test == Some(true) {
            target_opts.require_deployment_key();
        }
        // LogLevel/LogVerbose: everything logged while connecting is collected
        // for the terminal, and shown with the error if the connection fails.
        // A saved session keeps the host keys it trusts, for every hop.
        let trust = crate::ipc::session_commands::session_trust(&state, session_id.as_deref()).await;
        target_opts.trust = trust.clone();
        if x11_desktop.is_some() {
            crate::ssh::x11_desktop::apply(&mut target_opts, &host, &format!("{username}@{host}")).await?;
        }
        // The saved session's route ("Connect through") to this address,
        // from the session as stored: it leads to the server, or to its
        // first jump host, in place of the proxy and the WireGuard tunnel.
        // An other address with a way of its own keeps that.
        let mut lead = None;
        let mut wireguard = wireguard;
        if let Some(sid) = session_id.as_deref().filter(|s| !s.is_empty()) {
            let (stored, vias) = crate::ipc::session_commands::stored_session_and_via(&state, sid).await?;
            // An RDP session's file manager and a server management
            // session's text console go the session's way too.
            let main = crate::route::session::is_main(&stored, &host, port);
            if stored.kind == crate::state::SessionKind::Ssh {
                let alt = stored.alt_address(&host, port).filter(|_| !main);
                let via = match alt.and_then(|a| a.via_session_id.as_deref()) {
                    Some(id) => Some(crate::ipc::session_commands::stored_session(&state, id).await?),
                    None => None,
                };
                let route = via.as_ref().or_else(|| {
                    (!alt.is_some_and(|a| a.direct || a.via_wireguard.is_some())).then_some(&stored)
                });
                let selected;
                let current = if let Some(id) = one_off_credential_id.as_deref() {
                    selected = crate::ipc::session_commands::one_off_agent_key(&state, sid, id).await?;
                    selected.as_ref()
                } else {
                    session_pin(&stored)
                };
                let key_test = deployment_key_test.unwrap_or(false) && one_off_credential_id.is_none();
                check_target_pin(&auth, submitted_pin, hardware_test.as_ref().or(current), key_test)?;
                check_jump_pins(jump_chain.as_deref().unwrap_or_default(), route, via.is_some())?;
            }
            let uses_route = stored.route.is_some()
                && match stored.alt_address(&host, port) {
                    Some(a) if !main => a.via_wireguard.is_none() && a.via_session_id.is_none() && !a.direct,
                    _ => main,
                };
            if uses_route {
                lead = crate::route::session::for_session(&app, &state, Some(sid), &host, port, Some((&stored, &vias))).await?;
                proxy = None;
                wireguard = None;
            }
        }
        // A WireGuard route: only the one the saved session has for this
        // address, so a window cannot send the login into another network.
        let wireguard = wireguard.filter(|w| !w.is_empty());
        if let Some(wg) = &wireguard {
            let sid = crate::ipc::session_commands::require_session_id(session_id.as_deref())?;
            let stored = crate::ipc::session_commands::stored_session(&state, sid).await?;
            if wireguard_route(&stored, &host, port) != Some(wg.as_str()) {
                return Err(format!("'{}' does not go through this WireGuard tunnel. Connect again.", stored.name));
            }
        }
        if jump_chain.as_ref().is_none_or(|c| c.is_empty()) {
            target_opts.wireguard = wireguard.clone();
            target_opts.lead = lead.clone();
        }
        connlog = target_opts.log.as_ref().map(|(level, verbose)| crate::ssh::connlog::ConnLog::new(level.as_deref(), verbose));
        target_opts.connlog = connlog.clone();
        let span = connlog.as_ref().map_or_else(tracing::Span::none, |l| l.span());
        tracing::Instrument::instrument(async {
        let conn = if let Some(chain) = jump_chain {
            if chain.is_empty() {
                // No jump hosts, connect directly
                SshManager::connect(&id, &host, port, &username, auth, cols, rows, app.clone(), proxy, shell, login, target_opts)
                    .await
                    .map_err(|e| e.to_string())?
            } else {
                // Resolve every jump host's key before the closure below, which
                // cannot await.
                let mut jump_key_sources: Vec<Option<(Option<KeySource>, Option<String>)>> =
                    Vec::with_capacity(chain.len());
                for j in &chain {
                    jump_key_sources.push(Some(
                        resolve_key_source(&state, j.key_id.clone(), j.key_path.clone()).await?,
                    ));
                }

                // Build jump host params
                let first = std::cell::Cell::new(true);
                let jump_params: Result<Vec<JumpHostParams>, String> = chain
                    .into_iter()
                    .map(|mut j| {
                        let (jsource, jstored) = jump_key_sources
                            .remove(0)
                            .ok_or_else(|| "Jump host key could not be resolved".to_string())?;
                        let jauth = build_auth(
                            &j.auth_method,
                            j.password.take(),
                            jsource,
                            j.key_passphrase.take().filter(|p| !p.is_empty()).or(jstored),
                            false,
                        )?;
                        let mut opts: crate::ssh::client::HopOptions = crate::ssh::sshconf::session::login_plan(ssh_options.as_ref(), &j.host, j.port, &j.username, true, j.agent_key.as_ref()).into();
                        opts.trust = trust.clone();
                        // The tunnel carries the first hop.
                        let is_first = first.replace(false);
                        opts.wireguard = wireguard.clone().filter(|_| is_first);
                        opts.lead = lead.clone().filter(|_| is_first);
                        Ok(JumpHostParams {
                            host: std::mem::take(&mut j.host),
                            port: j.port,
                            username: std::mem::take(&mut j.username),
                            auth: jauth,
                            opts,
                        })
                    })
                    .collect();

                SshManager::connect_via_jump(
                    &id,
                    &host,
                    port,
                    &username,
                    auth,
                    jump_params?,
                    cols,
                    rows,
                    app.clone(),
                    shell,
                    login,
                    target_opts,
                )
                .await
                .map_err(|e| e.to_string())?
            }
        } else {
            SshManager::connect(&id, &host, port, &username, auth, cols, rows, app.clone(), proxy, shell, login, target_opts)
                .await
                .map_err(|e| e.to_string())?
        };
        Ok(conn)
        }, span).await
    });
    let connected = tokio::select! {
        biased;
        _ = cancel.cancelled() => Err("SSH connection cancelled".into()),
        result = attempt => result,
    };

    // Finish under the same lock used to cancel so a cancellation racing
    // the handshake either prevents registration or disconnects it.
    let connected = state.ssh_manager.lock().await.finish_connect(&id, connected);
    let info = match connected {
        Ok(info) => info,
        Err(e) => {
            let Some(cl) = connlog else { return Err(e) };
            crate::ssh::connlog::close(&cl);
            let lines = cl.take();
            return Err(if lines.is_empty() || cancel.is_cancelled() {
                e
            } else {
                format!("{e}\n\n{}", lines.join("\n"))
            });
        }
    };
    let connection_id = info.id;

    // Fire-and-forget: a slow or hung plugin hook must not block the IPC
    // return. dispatch_hook applies a per-hook timeout internally.
    let hook = hooks::session_connected(&connection_id, &host, &username);
    let plugin_mgr = state.plugin_manager.clone();
    tokio::spawn(async move {
        let mut mgr = plugin_mgr.lock().await;
        mgr.dispatch_hook(&hook, Some(&app)).await;
    });

    Ok(connection_id)
}

/// One address to check, as `ssh_probe_addresses` takes it.
#[derive(Debug, Clone, serde::Deserialize)]
pub struct ProbeTarget {
    pub host: String,
    pub port: u16,
}

/// Which of a session's addresses answer from here: a plain TCP connect to
/// each, all at once, closed again at once. For each, the milliseconds it
/// took, or `None` when it did not answer within `timeout_ms` (1500 unless
/// said). Nothing is sent, so no login or key goes anywhere.
#[tauri::command]
pub async fn ssh_probe_addresses(targets: Vec<ProbeTarget>, timeout_ms: Option<u64>) -> Vec<Option<u64>> {
    let limit = std::time::Duration::from_millis(timeout_ms.unwrap_or(1500).clamp(100, 10_000));
    let probes = targets.into_iter().map(|t| async move {
        // Not to be checked (one reached through a jump host).
        if t.host.trim().is_empty() || t.port == 0 {
            return None;
        }
        let start = std::time::Instant::now();
        match tokio::time::timeout(limit, tokio::net::TcpStream::connect((t.host.as_str(), t.port))).await {
            Ok(Ok(_)) => Some(start.elapsed().as_millis() as u64),
            Ok(Err(e)) => {
                tracing::debug!("probe {}:{}: {e}", t.host, t.port);
                None
            }
            Err(_) => None,
        }
    });
    futures_util::future::join_all(probes).await
}

#[tauri::command]
pub async fn ssh_send(
    state: tauri::State<'_, AppState>,
    connection_id: String,
    data: Vec<u8>,
) -> Result<(), String> {
    // A ZMODEM transfer holds the line.
    if crate::zmodem::intercept_input(&connection_id, &data) {
        return Ok(());
    }
    crate::history::input(&connection_id, &data);
    let manager = state.ssh_manager.lock().await;
    manager.send_data(&connection_id, &data).map_err(|e| e.to_string())
}

/// Called by the terminal once its data listener is attached: flushes any
/// buffered remote output (motd/banner) and switches to live streaming.
#[tauri::command]
pub async fn ssh_ready(
    state: tauri::State<'_, AppState>,
    connection_id: String,
) -> Result<(), String> {
    let manager = state.ssh_manager.lock().await;
    manager.mark_ready(&connection_id).map_err(|e| e.to_string())
}

/// Where session logs go when Settings leaves the folder empty, shown there
/// as the placeholder.
#[tauri::command]
pub fn session_log_default_dir() -> String {
    crate::ssh::session_log::default_dir().display().to_string()
}

/// Whether a custom logging folder can be used on this installation.
#[tauri::command]
pub async fn session_log_folder_exists(folder: String) -> bool {
    let folder = folder.trim();
    if folder.is_empty() {
        return true;
    }
    let path = std::path::Path::new(folder);
    path.is_absolute() && tokio::fs::metadata(path).await.is_ok_and(|metadata| metadata.is_dir())
}

/// The file log of a terminal stream, if it is writing or paused.
#[tauri::command]
pub fn session_log_status(stream: String) -> Option<crate::ssh::session_log::LogStatus> {
    crate::ssh::session_log::log_status(&stream)
}

/// Pauses or resumes a terminal's file log from the bottom bar.
#[tauri::command]
pub fn session_log_pause(stream: String, paused: bool) -> Option<crate::ssh::session_log::LogStatus> {
    crate::ssh::session_log::set_log_paused(&stream, paused)
}

/// Stops a terminal's file log and closes the file.
#[tauri::command]
pub fn session_log_stop(stream: String) -> bool {
    crate::ssh::session_log::stop_log(&stream)
}

/// The frontend's host-key verification dialog reports the user's decision,
/// un-parking the SSH handshake that's waiting on `check_server_key`.
/// `save`: false for Accept once; absent means save, as Accept always did.
#[tauri::command]
pub fn ssh_hostkey_response(prompt_id: String, accept: bool, save: Option<bool>) {
    crate::ssh::client::resolve_hostkey_prompt(&prompt_id, crate::ssh::session_hostkeys::Answer::from_reply(accept, save));
}

/// The answer to a login question (password, passphrase, keyboard-interactive,
/// yes/no); `None` when the user cancelled.
#[tauri::command]
pub fn ssh_auth_prompt_response(prompt_id: String, answers: Option<Vec<String>>) {
    crate::ssh::prompt::resolve(&prompt_id, answers);
}

#[tauri::command]
pub async fn ssh_resize(
    state: tauri::State<'_, AppState>,
    connection_id: String,
    cols: u16,
    rows: u16,
) -> Result<(), String> {
    let manager = state.ssh_manager.lock().await;
    manager.resize(&connection_id, cols, rows).map_err(|e| e.to_string())
}

/// Make a connection's files go over SCP: an SCP session's, whose server
/// may have no SFTP subsystem (see `sftp::scp`).
#[tauri::command]
pub async fn ssh_files_scp(
    state: tauri::State<'_, AppState>,
    connection_id: String,
) -> Result<(), String> {
    let manager = state.ssh_manager.lock().await;
    manager.set_scp(&connection_id).await.map_err(|e| e.to_string())
}

#[tauri::command]
pub async fn ssh_disconnect(
    app: tauri::AppHandle,
    state: tauri::State<'_, AppState>,
    connection_id: String,
) -> Result<(), String> {
    let mut manager = state.ssh_manager.lock().await;
    if manager.cancel_connect(&connection_id) {
        return Ok(());
    }
    manager.disconnect(&connection_id).map_err(|e| e.to_string())?;
    drop(manager);
    // Transfers on this connection end with it, rather than being left
    // waiting on a channel that is gone (#161).
    crate::ipc::sftp_commands::cancel_transfers_on(&state, &connection_id);
    crate::ssh::x11_apps::forget(&connection_id);

    // Fire-and-forget hook dispatch (see ssh_connect for rationale).
    let hook = hooks::session_disconnected(&connection_id);
    let plugin_mgr = state.plugin_manager.clone();
    let app_for_hook = app.clone();
    tokio::spawn(async move {
        let mut mgr = plugin_mgr.lock().await;
        mgr.dispatch_hook(&hook, Some(&app_for_hook)).await;
    });

    Ok(())
}

#[tauri::command]
pub async fn ssh_list_connections(
    state: tauri::State<'_, AppState>,
) -> Result<Vec<ConnectionInfo>, String> {
    let manager = state.ssh_manager.lock().await;
    Ok(manager.list_connections())
}

/// The algorithms the connection's key exchange settled on, for the tab's
/// tooltip; `None` before the first one or on a shared connection.
#[tauri::command]
pub async fn ssh_connection_algorithms(
    state: tauri::State<'_, AppState>,
    connection_id: String,
) -> Result<Option<crate::ssh::client::NegotiatedAlgorithms>, String> {
    let manager = state.ssh_manager.lock().await;
    manager.algorithms(&connection_id).map_err(|e| e.to_string())
}

/// X11 forwarding on the connection, for the terminal bar's X11 mark;
/// `None` when the session does not ask for it.
#[tauri::command]
pub async fn ssh_x11_status(state: tauri::State<'_, AppState>, connection_id: String) -> Result<Option<crate::ssh::x11::X11Status>, String> {
    let manager = state.ssh_manager.lock().await;
    manager.x11_status(&connection_id).map_err(|e| e.to_string())
}

/// What the server needs for X11 forwarding (X11Forwarding, xauth), read
/// over the open connection. Changes nothing.
#[tauri::command]
pub async fn ssh_x11_server_check(state: tauri::State<'_, AppState>, connection_id: String) -> Result<crate::ssh::x11_check::X11ServerReport, String> {
    let handle = {
        let manager = state.ssh_manager.lock().await;
        manager.get_handle(&connection_id).map_err(|e| e.to_string())?
    };
    let (out, _, _) = crate::ssh::client::exec_on_connection_with_exit_code_timeout(&handle, &crate::ssh::x11_check::check_command(), std::time::Duration::from_secs(20))
        .await
        .map_err(|e| e.to_string())?;
    Ok(crate::ssh::x11_check::parse_check(&out))
}

/// Starts an X program on the tab's connection, without a shell (see
/// `ssh::x11_apps`). Needs X11 forwarding set up for the connection.
#[tauri::command]
pub async fn ssh_x11_run(app: tauri::AppHandle, state: tauri::State<'_, AppState>, connection_id: String, command: String) -> Result<crate::ssh::x11_apps::XApp, String> {
    let (handle, auth) = {
        let manager = state.ssh_manager.lock().await;
        manager.x11_target(&connection_id).map_err(|e| e.to_string())?
    };
    let auth = auth.ok_or("X11 forwarding is not set up for this connection")?;
    crate::ssh::x11_apps::run(&handle, &auth, &connection_id, &command, Some(app)).await
}

/// The X programs started on the connection, newest first.
#[tauri::command]
pub async fn ssh_x11_apps(connection_id: String) -> Vec<crate::ssh::x11_apps::XApp> {
    crate::ssh::x11_apps::list(&connection_id)
}

/// Ends an X program started on the connection.
#[tauri::command]
pub async fn ssh_x11_app_stop(connection_id: String, id: u64) -> bool {
    crate::ssh::x11_apps::stop(&connection_id, id)
}

/// Clears the ended programs from the list.
#[tauri::command]
pub async fn ssh_x11_apps_clear(connection_id: String) {
    crate::ssh::x11_apps::clear_ended(&connection_id)
}

/// OS probes answer at once or not at all.
const OS_PROBE_TIMEOUT: std::time::Duration = std::time::Duration::from_secs(10);

/// Detect the remote operating system. Probes, in order:
/// 1. `/etc/os-release` (Linux; MSYS2/Cygwin on Windows ship one too)
/// 2. `uname -s` (macOS, BSDs; Git Bash on Windows answers `MINGW64_NT-10.0`)
/// 3. `cmd /c ver` (Windows, whatever its default shell)
/// Returns a lowercase distro ID (e.g. "debian", "ubuntu", "alpine",
/// "raspbian" for Raspberry Pi OS),
/// "windows", or "unknown" when nothing answered: a router or a restricted
/// shell is not Linux, and guessing so put a penguin on it for good.
/// (Ported from the ReachQ fork by CPTProgrammer.)
#[tauri::command]
pub async fn ssh_detect_os(
    state: tauri::State<'_, AppState>,
    connection_id: String,
) -> Result<String, String> {
    let handle = {
        let manager = state.ssh_manager.lock().await;
        manager.get_handle(&connection_id).map_err(|e| e.to_string())?
    };

    // Exit codes matter: cmd.exe on Windows answers `cat` with an error on
    // stderr, and a shell that prints a banner must not pass for an answer.
    // MikroTik RouterOS runs exec commands in its own CLI, which answers
    // `cat` with "bad command name", so look at the text before the code.
    // A BMC's CLI (Dell iDRAC's racadm, HPE iLO's SMASH CLP) answers
    // everything with exit code 0, so its text is checked too, and the
    // os-release answer must look like one.
    let release = exec_on_connection_with_exit_code_timeout(&handle, "cat /etc/os-release", OS_PROBE_TIMEOUT).await;
    if let Ok((out, err, _)) = &release {
        if let Some(os) = os_from_cli_reply(out).or_else(|| os_from_cli_reply(err)) {
            return Ok(os.to_string());
        }
    }
    let unix = match release {
        Ok((out, _, 0)) if looks_like_os_release(&out) => Some(os_from_os_release(&out)),
        _ => match exec_on_connection_with_exit_code_timeout(&handle, "uname -s", OS_PROBE_TIMEOUT).await {
            Ok((out, err, code)) => {
                if let Some(os) = os_from_cli_reply(&out).or_else(|| os_from_cli_reply(&err)) {
                    return Ok(os.to_string());
                }
                if code == 0 { os_from_uname(&out) } else { None }
            }
            Err(_) => None,
        },
    };
    if let Some(os) = unix {
        // UniFi consoles run Debian and UniFi access points and switches a
        // BusyBox Linux; both carry Ubiquiti's board files.
        if os != "windows" && os != "darwin" && probe_says_yes(&handle, UNIFI_PROBE).await {
            return Ok("unifi".to_string());
        }
        // Raspberry Pi OS (64-bit, and 32-bit since Bookworm) says ID=debian;
        // only the old 32-bit Raspbian says ID=raspbian. Ubuntu or another
        // distro on a Pi keeps its own name.
        if (os == "debian" || os == "linux") && probe_says_yes(&handle, RASPBERRY_PI_PROBE).await {
            return Ok("raspbian".to_string());
        }
        return Ok(os);
    }
    if let Ok((out, _, 0)) = exec_on_connection_with_exit_code_timeout(&handle, "cmd /c ver", OS_PROBE_TIMEOUT).await {
        if out.to_lowercase().contains("windows") {
            return Ok("windows".to_string());
        }
    }
    // A RouterOS that answered `cat` with nothing at all still knows this.
    if let Ok((out, _, _)) = exec_on_connection_with_exit_code_timeout(&handle, "/system resource print", OS_PROBE_TIMEOUT).await {
        if is_routeros_resource(&out) {
            return Ok("mikrotik".to_string());
        }
    }
    // An iDRAC whose error text named nothing still answers racadm.
    if let Ok((out, _, _)) = exec_on_connection_with_exit_code_timeout(&handle, "racadm getsysinfo", OS_PROBE_TIMEOUT).await {
        if is_idrac_text(&out) {
            return Ok("idrac".to_string());
        }
    }
    Ok("unknown".to_string())
}

/// Whether a shell ran `probe` and it succeeded: the probe must print
/// [`PROBE_YES`] on a line of its own. An exit code alone is not enough, as
/// a BMC's CLI answers every command with 0 and may echo the command back.
async fn probe_says_yes(handle: &crate::ssh::client::SharedHandle, probe: &str) -> bool {
    let command = format!("( {} ) && echo {}", probe, PROBE_YES);
    match exec_on_connection_with_exit_code_timeout(handle, &command, OS_PROBE_TIMEOUT).await {
        Ok((out, _, 0)) => said_yes(&out),
        _ => false,
    }
}

const PROBE_YES: &str = "reacher-cm-probe-yes";

fn said_yes(out: &str) -> bool {
    out.lines().any(|line| line.trim() == PROBE_YES)
}

/// Succeeds only on a Ubiquiti device: UniFi OS consoles ship
/// `ubnt-device-info`, access points and switches `/etc/board.info` and
/// `mca-cli-op`.
const UNIFI_PROBE: &str = "test -e /etc/board.info || test -e /usr/bin/ubnt-device-info || test -e /sbin/ubnt-device-info || command -v mca-cli-op >/dev/null 2>&1";

/// Succeeds only on a Raspberry Pi running Raspberry Pi OS, which ships
/// `/etc/rpi-issue`; the board's device-tree model names it too.
const RASPBERRY_PI_PROBE: &str = "test -e /etc/rpi-issue || grep -qa 'Raspberry Pi' /proc/device-tree/model 2>/dev/null";

/// A device CLI that answered a shell command in its own words: MikroTik
/// RouterOS, Dell iDRAC's racadm, HPE iLO's SMASH CLP, or another BMC's
/// CLP ("bmc", shown as server management).
fn os_from_cli_reply(text: &str) -> Option<&'static str> {
    if is_routeros_reply(text) {
        Some("mikrotik")
    } else if is_idrac_text(text) {
        Some("idrac")
    } else if is_smash_clp_reply(text) {
        Some(if text.to_lowercase().contains("ilo") { "ilo" } else { "bmc" })
    } else {
        None
    }
}

/// Dell iDRAC's racadm, as in `ERROR: Invalid subcommand specified.` with a
/// pointer to `racadm help`, or `getsysinfo`'s `RAC Information:`.
fn is_idrac_text(text: &str) -> bool {
    let text = text.to_lowercase();
    text.contains("racadm") || text.contains("idrac") || text.contains("invalid subcommand") || text.contains("rac information")
}

/// A DMTF SMASH CLP (HPE iLO, older iDRACs, Supermicro, Lenovo IMM), which
/// answers with `status=2`, `status_tag=COMMAND PROCESSING FAILED` and
/// `error_tag=COMMAND NOT RECOGNIZED`.
fn is_smash_clp_reply(text: &str) -> bool {
    let text = text.to_lowercase();
    text.contains("status_tag=") || text.contains("command not recognized") || text.contains("command processing failed")
}

/// An os-release file is `KEY=value` lines; a CLI's error text is not.
fn looks_like_os_release(text: &str) -> bool {
    text.lines().any(|line| {
        let line = line.trim();
        ["ID=", "NAME=", "PRETTY_NAME=", "VERSION_ID="].iter().any(|k| line.starts_with(k))
    })
}

/// The RouterOS CLI's answer to a command it does not have, such as
/// `bad command name cat (line 1 column 1)`.
pub(crate) fn is_routeros_reply(text: &str) -> bool {
    let text = text.to_lowercase();
    text.contains("bad command name") || text.contains("expected end of command")
}

/// `/system resource print` on RouterOS lists `platform: MikroTik`.
fn is_routeros_resource(text: &str) -> bool {
    text.lines().any(|line| {
        let line = line.trim().to_lowercase();
        line.starts_with("platform:") && line.contains("mikrotik")
    })
}

/// The `ID=` of an os-release file (not `ID_LIKE=`). MSYS2, MinGW and Cygwin
/// ship one on a Windows host; WSL's is its real distro, which is right.
fn os_from_os_release(text: &str) -> String {
    for line in text.lines() {
        if let Some(rest) = line.trim().strip_prefix("ID=") {
            let id = rest.trim().trim_matches(|c| c == '"' || c == '\'').to_lowercase();
            if id.is_empty() {
                break;
            }
            if id.contains("msys") || id.contains("mingw") || id.contains("cygwin") {
                return "windows".to_string();
            }
            return id;
        }
    }
    // An os-release without an ID is still a Linux system.
    "linux".to_string()
}

/// `uname -s`, lowercased. Git Bash, MSYS and Cygwin on Windows answer
/// `MINGW64_NT-10.0-19045`, `MSYS_NT-…` or `CYGWIN_NT-…`.
fn os_from_uname(text: &str) -> Option<String> {
    let os = text.lines().next()?.trim().to_lowercase();
    // A kernel name is one word; an error sentence from a device CLI is not.
    if os.is_empty() || os.contains(char::is_whitespace) || os.contains(':') {
        return None;
    }
    if os.contains("_nt") {
        return Some("windows".to_string());
    }
    Some(os)
}

#[cfg(test)]
mod detect_os_tests {
    use super::*;

    #[test]
    fn os_release_gives_its_id() {
        let ubuntu = "NAME=\"Ubuntu\"\nID_LIKE=debian\nID=ubuntu\nVERSION_ID=\"24.04\"\n";
        assert_eq!(os_from_os_release(ubuntu), "ubuntu");
        assert_eq!(os_from_os_release("ID='alpine'\n"), "alpine");
        assert_eq!(os_from_os_release("NAME=Something\n"), "linux");
    }

    #[test]
    fn msys_and_cygwin_are_windows() {
        assert_eq!(os_from_os_release("ID=msys2\n"), "windows");
        assert_eq!(os_from_os_release("ID=cygwin\n"), "windows");
        assert_eq!(os_from_uname("MINGW64_NT-10.0-19045\n").as_deref(), Some("windows"));
        assert_eq!(os_from_uname("CYGWIN_NT-10.0\n").as_deref(), Some("windows"));
    }

    #[test]
    fn uname_gives_the_kernel() {
        assert_eq!(os_from_uname("Darwin\n").as_deref(), Some("darwin"));
        assert_eq!(os_from_uname("FreeBSD\n").as_deref(), Some("freebsd"));
        assert_eq!(os_from_uname("  \n"), None);
    }

    #[test]
    fn routeros_answers_are_mikrotik() {
        assert!(is_routeros_reply("bad command name cat (line 1 column 1)\n"));
        assert!(is_routeros_reply("expected end of command (line 1 column 5)"));
        assert!(!is_routeros_reply("cat: /etc/os-release: No such file or directory"));
        let resource = "                   uptime: 3d2h\n                  version: 7.16 (stable)\n              board-name: hAP ax2\n                 platform: MikroTik\n";
        assert!(is_routeros_resource(resource));
        assert!(!is_routeros_resource("sh: /system: not found\n"));
    }

    #[test]
    fn bmc_cli_answers_are_not_linux() {
        // racadm answers `cat /etc/os-release` with exit code 0.
        let racadm = "ERROR: Invalid subcommand specified.\nFor valid subcommands, run racadm help.\n";
        assert!(!looks_like_os_release(racadm));
        assert_eq!(os_from_cli_reply(racadm), Some("idrac"));
        assert!(is_idrac_text("RAC Information:\nRAC Date/Time = ...\nFirmware Version = 7.00.00.00\n"));
        assert_eq!(os_from_uname(racadm), None);
        let ilo = "status=2\nstatus_tag=COMMAND PROCESSING FAILED\nerror_tag=COMMAND NOT RECOGNIZED\n</>hpiLO-> ";
        assert_eq!(os_from_cli_reply(ilo), Some("ilo"));
        let clp = "status=2\nstatus_tag=COMMAND PROCESSING FAILED\nerror_tag=COMMAND NOT RECOGNIZED\n";
        assert_eq!(os_from_cli_reply(clp), Some("bmc"));
        assert_eq!(os_from_cli_reply("cat: /etc/os-release: No such file or directory"), None);
        assert_eq!(os_from_cli_reply("bad command name cat (line 1 column 1)"), Some("mikrotik"));
    }

    #[test]
    fn os_release_must_look_like_one() {
        assert!(looks_like_os_release("NAME=\"Ubuntu\"\nID=ubuntu\n"));
        assert!(looks_like_os_release("  ID=alpine\n"));
        assert!(!looks_like_os_release(""));
        assert!(!looks_like_os_release("Welcome to the device CLI\n"));
    }

    #[test]
    fn a_probe_needs_its_own_line() {
        assert!(said_yes("reacher-cm-probe-yes\n"));
        // A CLI that echoes the command back has not run it.
        assert!(!said_yes("ERROR: unknown command ( test -e /etc/board.info ) && echo reacher-cm-probe-yes\n"));
        assert!(!said_yes(""));
    }
}

/// The tmux start script for a WSL tab, which runs it with
/// `wsl.exe -e sh -c <script>` (see `ssh::tmux::start_script`).
#[tauri::command]
pub fn tmux_start_script(start: crate::ssh::tmux::TmuxStart) -> Result<String, String> {
    crate::ssh::tmux::start_script(&start, None)
}

/// What the tmux picker chose while connection `connection_id` opened,
/// once: `{ "name": "main" }`, `{ "name": null }` for no tmux, or null
/// when nothing was asked.
#[tauri::command]
pub fn ssh_tmux_chosen(connection_id: String) -> Option<serde_json::Value> {
    crate::ssh::tmux::take_chosen(&connection_id).map(|name| serde_json::json!({ "name": name }))
}

/// The server's tmux sessions, for a tab's "Switch tmux session".
#[tauri::command]
pub async fn ssh_tmux_list(
    state: tauri::State<'_, AppState>,
    connection_id: String,
    tool: Option<crate::ssh::tmux::Tool>,
) -> Result<Vec<crate::ssh::tmux::Listed>, String> {
    let tool = tool.unwrap_or_default();
    let handle = {
        let manager = state.ssh_manager.lock().await;
        manager.get_handle(&connection_id).map_err(|e| e.to_string())?
    };
    let out = crate::ssh::client::exec_on_connection(&handle, crate::ssh::tmux::list_command(tool)).await.map_err(|e| e.to_string())?;
    Ok(crate::ssh::tmux::parse_list_of(tool, &out))
}

/// The windows of a tab's tmux session, as its view (`{name}-{view}`) sees them.
#[tauri::command]
pub async fn ssh_tmux_windows(
    state: tauri::State<'_, AppState>,
    connection_id: String,
    name: String,
    view: String,
) -> Result<Vec<crate::ssh::tmux::Window>, String> {
    let view = crate::ssh::tmux::view_name(&name, &view)?;
    let handle = {
        let manager = state.ssh_manager.lock().await;
        manager.get_handle(&connection_id).map_err(|e| e.to_string())?
    };
    let out = crate::ssh::client::exec_on_connection(&handle, &crate::ssh::tmux::windows_command(&view)).await.map_err(|e| e.to_string())?;
    Ok(crate::ssh::tmux::parse_windows(&out))
}

/// Switch, rename, close or open a window in a tab's tmux view.
#[tauri::command]
pub async fn ssh_tmux_window(
    state: tauri::State<'_, AppState>,
    connection_id: String,
    name: String,
    view: String,
    op: crate::ssh::tmux::WindowOp,
    shell: Option<String>,
) -> Result<(), String> {
    let view = crate::ssh::tmux::view_name(&name, &view)?;
    let command = crate::ssh::tmux::window_command(&view, &op, shell.as_deref())?;
    let handle = {
        let manager = state.ssh_manager.lock().await;
        manager.get_handle(&connection_id).map_err(|e| e.to_string())?
    };
    let (_, err, code) = crate::ssh::client::exec_on_connection_with_exit_code_timeout(&handle, &command, std::time::Duration::from_secs(15))
        .await
        .map_err(|e| e.to_string())?;
    if code != 0 {
        let err = err.trim();
        return Err(if err.is_empty() { format!("tmux exited with {code}") } else { err.to_string() });
    }
    Ok(())
}

/// Ends a tab's tmux session for good (the tab's own connection runs it),
/// with the sessions other tabs joined it as.
#[tauri::command]
pub async fn ssh_tmux_kill(
    state: tauri::State<'_, AppState>,
    connection_id: String,
    name: String,
    tool: Option<crate::ssh::tmux::Tool>,
) -> Result<(), String> {
    let command = crate::ssh::tmux::kill_command(&name, tool.unwrap_or_default())?;
    let handle = {
        let manager = state.ssh_manager.lock().await;
        manager.get_handle(&connection_id).map_err(|e| e.to_string())?
    };
    crate::ssh::client::exec_on_connection(&handle, &command).await.map_err(|e| e.to_string())?;
    Ok(())
}

/// Inspect a key-file path so the UI can warn when the user picked the wrong
/// file (e.g. an OpenSSH public key) and suggest the right private key from the
/// same folder. Pure filesystem read — no connection or state required.
#[tauri::command]
pub fn inspect_key_file(path: String) -> crate::ssh::keyfile::KeyFileInfo {
    crate::ssh::keyfile::classify_path(&path)
}

#[cfg(test)]
mod auth_choice_tests {
    use super::*;

    #[test]
    fn reconnect_checks_current_target_and_jump_pins() {
        use serde_json::json;
        let old = AgentKey { immurok: true, fingerprint: "old".into() };
        let new = AgentKey { immurok: true, fingerprint: "new".into() };
        let stored: SessionConfig = serde_json::from_value(json!({
            "id":"s", "name":"server", "host":"server", "port":22, "username":"user", "tags":[],
            "auth_method":{"type":"Agent","agent_key":new},
            "jump_chain":[{"host":"jump","port":22,"username":"user","auth_method":{"type":"Agent","agent_key":new}}]
        })).unwrap();
        let mut jumps: Vec<JumpHostConnectParams> = serde_json::from_value(json!([
            {"host":"jump","port":22,"username":"user","authMethod":"agent","agentKey":new}
        ])).unwrap();
        let current = session_pin(&stored);
        let agent = build_auth("agent", None, None, None, false).unwrap();
        assert!(check_target_pin(&agent, Some(&new), current, false).is_ok());
        assert!(check_target_pin(&agent, Some(&old), current, false).is_err());
        assert!(check_target_pin(&agent, Some(&old), None, false).is_err());
        assert!(check_target_pin(&agent, None, current, false).is_err());
        assert!(check_jump_pins(&jumps, Some(&stored), false).is_ok());
        jumps[0].agent_key = Some(old);
        assert!(check_jump_pins(&jumps, Some(&stored), false).is_err());
        jumps[0].agent_key = None;
        assert!(check_jump_pins(&jumps, Some(&stored), false).is_err());
    }

    #[test]
    fn pinning_blocks_previously_open_password_and_private_key_tabs() {
        let pin = AgentKey { immurok: true, fingerprint: "new".into() };
        let password = build_auth("password", Some("pw".into()), None, None, false).unwrap();
        let private = build_auth("key", None, key(), None, false).unwrap();
        let fallback = build_auth("key", None, key(), None, true).unwrap();
        let file = build_auth("key", None, Some(KeySource::Path("id".into())), None, false).unwrap();
        for auth in [&password, &private, &fallback, &file] {
            assert_eq!(check_target_pin(auth, None, Some(&pin), false).unwrap_err(), STALE_PIN);
            assert!(check_target_pin(auth, Some(&pin), Some(&pin), false).is_err());
            assert!(check_target_pin(auth, None, None, false).is_ok());
        }
        assert!(check_target_pin(&private, None, Some(&pin), true).is_ok());
        for auth in [&password, &fallback, &file] {
            assert!(check_target_pin(auth, None, Some(&pin), true).is_err());
        }
    }

    fn key() -> Option<KeySource> {
        Some(KeySource::Material("k".into()))
    }

    /// Each kind of session offers what it names and nothing else, as PuTTY
    /// (userauth2-client.c filters Pageant down to the configured key) and
    /// OpenSSH with IdentitiesOnly do. No other key, no password on the side.
    #[test]
    fn a_session_offers_only_what_it_names() {
        let k = build_auth("key", Some("pw".into()), key(), None, false).unwrap();
        assert!(k.key.is_some() && !k.allow_agent && k.password.is_none());

        let p = build_auth("password", Some("pw".into()), None, None, true).unwrap();
        assert!(p.password.is_some() && !p.allow_agent && p.key.is_none());

        let a = build_auth("agent", None, None, None, false).unwrap();
        assert!(a.allow_agent && a.key.is_none() && a.password.is_none());
    }

    #[test]
    fn the_agent_backs_a_key_only_when_the_session_asks() {
        assert!(build_auth("key", None, key(), None, true).unwrap().allow_agent);
    }
}

/// Run `rz` (kind `receive`) or a folder's `sz -f` (`send-folder`) on a
/// channel of its own, for a tab where the terminal cannot carry ZMODEM
/// (tmux). With `tmux_name` it runs in the folder that tmux pane is in.
/// Returns the id its `zmodem-{id}` events and answers use.
#[tauri::command]
pub async fn ssh_zmodem_exec(
    state: tauri::State<'_, AppState>,
    app_handle: tauri::AppHandle,
    connection_id: String,
    kind: crate::zmodem::ssh_exec::ExecKind,
    tmux_name: Option<String>,
    tmux_view: Option<String>,
) -> Result<String, String> {
    use crate::zmodem::ssh_exec::{self, ExecKind};
    let target = match (tmux_name.as_deref(), tmux_view.as_deref()) {
        (Some(name), Some(view)) if !view.is_empty() => Some(crate::ssh::tmux::view_name(name, view)?),
        (Some(name), _) if crate::ssh::tmux::valid_name(name) => Some(name.to_string()),
        (Some(name), _) => return Err(format!("'{name}' is not a tmux session this app uses")),
        (None, _) => None,
    };
    let handle = {
        let manager = state.ssh_manager.lock().await;
        manager.get_handle(&connection_id).map_err(|e| e.to_string())?
    };
    let id = format!("{connection_id}-zx");
    let direction = match kind {
        ExecKind::Receive => crate::zmodem::Direction::Upload,
        ExecKind::SendFolder => crate::zmodem::Direction::Download,
    };
    let command = ssh_exec::command(kind, target.as_deref());
    tauri::async_runtime::spawn(ssh_exec::run(app_handle, handle, id.clone(), direction, command));
    Ok(id)
}
