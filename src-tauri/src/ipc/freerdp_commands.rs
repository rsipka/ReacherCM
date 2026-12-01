//! Launch the locally installed FreeRDP 3 client in its own window.

use std::path::{Path, PathBuf};
use std::process::{ExitStatus, Stdio};
use std::time::Duration;

use base64::Engine as _;
use serde::Deserialize;
use tauri::ipc::Channel;
use tokio::io::AsyncWriteExt;
use tokio::process::Command;
use zeroize::Zeroizing;

use crate::state::{AppState, SessionKind};

use super::editor_detect::is_program;
use super::session_commands::{desktop_ref, stored_session_for_desktop};

fn executable(path: &Path) -> bool {
    // Windows batch files are interpreted by cmd.exe. Launch native clients only.
    path.is_absolute()
        && (!cfg!(windows)
            || path
                .extension()
                .is_some_and(|ext| ext.eq_ignore_ascii_case("exe")))
        && is_program(path)
}

fn find_program(custom: Option<&str>, remote_app: bool) -> Option<PathBuf> {
    if let Some(custom) = custom.map(str::trim).filter(|s| !s.is_empty()) {
        let path = PathBuf::from(custom);
        return executable(&path).then_some(path);
    }

    let mut dirs: Vec<_> = std::env::var_os("PATH")
        .iter()
        .flat_map(std::env::split_paths)
        .collect();
    if cfg!(windows) {
        if let Some(local) = std::env::var_os("LOCALAPPDATA").map(PathBuf::from) {
            dirs.push(local.join("Microsoft/WinGet/Links"));
        }
        dirs.extend(
            ["ProgramFiles", "ProgramFiles(x86)"]
                .into_iter()
                .filter_map(std::env::var_os)
                .map(|dir| PathBuf::from(dir).join("FreeRDP")),
        );
    } else {
        dirs.extend(
            [
                "/usr/local/bin",
                "/usr/bin",
                "/opt/homebrew/bin",
                "/opt/local/bin",
            ]
            .map(PathBuf::from),
        );
        if let Some(home) = dirs::home_dir() {
            dirs.push(home.join(".local/bin"));
        }
    }

    // Prefer the SDL client, which can show certificate prompts in its GUI;
    // but it has no RemoteApp windows, so a RemoteApp looks for the native
    // client first.
    let sdl = [
        "sdl-freerdp3",
        "sdl-freerdp",
        "sdl3-freerdp",
        "sdl2-freerdp",
    ];
    let native: &[&str] = if cfg!(windows) {
        &["wfreerdp"]
    } else {
        &["xfreerdp3", "xfreerdp", "wlfreerdp3", "wlfreerdp"]
    };
    let order: Vec<&str> = if remote_app {
        native.iter().copied().chain(sdl).collect()
    } else {
        sdl.into_iter().chain(native.iter().copied()).collect()
    };
    order
        .into_iter()
        .find_map(|name| {
            let file_name = format!("{name}{}", std::env::consts::EXE_SUFFIX);
            dirs.iter()
                .map(|dir| dir.join(&file_name))
                .find(|path| executable(path))
        })
}

#[tauri::command]
pub fn freerdp_find(program: Option<String>) -> Option<String> {
    find_program(program.as_deref(), false).map(|path| path.to_string_lossy().into_owned())
}

#[derive(Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct FreerdpLaunchParams {
    host: String,
    port: u16,
    username: String,
    domain: Option<String>,
    password: Option<String>,
    use_password_ref: bool,
    clipboard: Option<String>,
    graphics_pipeline: bool,
    share_path: Option<String>,
    program: Option<String>,
    /// The session's own RDP settings; the ones FreeRDP has a switch for are passed on.
    #[serde(default)]
    rdp: Option<crate::rdp::options::RdpOptions>,
}

impl FreerdpLaunchParams {
    fn input(
        &self,
        password: &str,
        certificate: Option<&str>,
    ) -> Result<Zeroizing<String>, String> {
        let host = self
            .host
            .trim()
            .trim_start_matches('[')
            .trim_end_matches(']');
        if host.is_empty() || self.port == 0 {
            return Err("FreeRDP requires a host and port.".into());
        }
        let address = if host.contains(':') {
            format!("[{host}]:{}", self.port)
        } else {
            format!("{host}:{}", self.port)
        };

        // FreeRDP accepts one argument per line. Reject line and NUL injection
        // even for inputs from imported and shared sessions.
        let fields = [
            host,
            &self.username,
            self.domain.as_deref().unwrap_or(""),
            password,
            self.share_path.as_deref().unwrap_or(""),
            self.rdp.as_ref().and_then(|o| o.program.as_deref()).unwrap_or(""),
            self.rdp.as_ref().and_then(|o| o.work_dir.as_deref()).unwrap_or(""),
            self.rdp.as_ref().and_then(|o| o.app_args.as_deref()).unwrap_or(""),
        ];
        let o = self.rdp.as_ref();
        let more = o.into_iter().flat_map(|o| {
            o.drives.iter().flatten().map(String::as_str).chain([o.kdc.as_deref(), o.gateway.as_deref(), o.gateway_user.as_deref(), o.gateway_password.as_deref()].into_iter().flatten())
        });
        if fields.into_iter().chain(more).any(|s| s.contains(['\r', '\n', '\0'])) {
            return Err(
                "FreeRDP cannot pass connection fields containing a line break or NUL.".into(),
            );
        }
        let options = self.rdp.clone().unwrap_or_default();
        let size = match options.resolution.as_deref().and_then(crate::rdp::options::parse_resolution) {
            Some((w, h)) => format!("/size:{w}x{h}\n/smart-sizing\n"),
            None => "/dynamic-resolution\n".to_owned(),
        };
        let mut input = Zeroizing::new(format!("/v:{address}\n/u:{}\n{size}", self.username));
        input.push_str(&freerdp_option_args(&options)?);
        if let Some(domain) = self.domain.as_deref().filter(|s| !s.is_empty()) {
            input.push_str("/d:");
            input.push_str(domain);
            input.push('\n');
        }
        if self.graphics_pipeline {
            input.push_str("/gfx\n");
        }
        if let Some(certificate) = certificate {
            input.push_str(certificate);
            input.push('\n');
        }
        input.push_str(match self.clipboard.as_deref() {
            Some("off") => "-clipboard\n",
            Some("text") => "/clipboard:files-to:off\n",
            _ => "+clipboard\n",
        });
        if let Some(path) = self.share_path.as_deref() {
            if path.contains(',') || !Path::new(path).is_absolute() || !Path::new(path).is_dir() {
                return Err("FreeRDP drive sharing requires an existing absolute folder path without commas.".into());
            }
            input.push_str("/drive:Reacher,");
            input.push_str(path);
            input.push('\n');
        }

        input.reserve("/p:".len() + password.len() + 1);
        input.push_str("/p:");
        input.push_str(password);
        input.push('\n');
        Ok(input)
    }
}

/// FreeRDP switches for the session's own settings, one per line. Only those
/// FreeRDP has; keep-alive, the jiggler and sound quality are IronRDP's alone.
fn freerdp_option_args(o: &crate::rdp::options::RdpOptions) -> Result<String, String> {
    let mut args = String::new();
    let mut line = |arg: &str| {
        args.push_str(arg);
        args.push('\n');
    };
    if let Some(scale) = o.scale.filter(|s| (100..=500).contains(s)) {
        line(&format!("/scale-desktop:{scale}"));
    }
    if let Some(depth) = o.color_depth.filter(|d| *d == 16 || *d == 32) {
        line(&format!("/bpp:{depth}"));
    }
    if let Some(layout) = o.keyboard_layout.filter(|l| *l != 0) {
        line(&format!("/kbd:layout:0x{layout:08X}"));
    }
    if o.sound.as_deref() == Some("off") {
        line("/audio-mode:2");
    }
    match o.performance.as_deref() {
        Some("fast") => ["-wallpaper", "-themes", "-menu-anims", "-window-drag", "-fonts"].into_iter().for_each(&mut line),
        Some("best") => ["+wallpaper", "+themes", "+menu-anims", "+window-drag", "+fonts", "+aero"].into_iter().for_each(&mut line),
        _ => {}
    }
    if o.compression == Some(false) {
        line("-compression");
    }
    if o.admin == Some(true) {
        line("/admin");
    }
    // More folders as drives, and every local drive; a name or path with a
    // comma cannot be said in FreeRDP's argument.
    for path in o.drives.iter().flatten() {
        let name = Path::new(path).file_name().and_then(|n| n.to_str()).unwrap_or("Drive");
        if path.contains(',') || name.contains(',') || !Path::new(path).is_absolute() {
            return Err("FreeRDP drive sharing requires absolute folder paths without commas.".into());
        }
        line(&format!("/drive:{name},{path}"));
    }
    if o.all_drives == Some(true) {
        line("+drives");
        line("+home-drive");
    }
    // An RD Gateway. FreeRDP logs in to it with the session's login unless
    // given one of its own; values go in one comma-separated argument.
    if let Some((host, port)) = o.gateway_endpoint() {
        let mut gw = format!("/gateway:g:{host}:{port}");
        if let Some(user) = o.gateway_user.as_deref() {
            let password = o.gateway_password.as_deref().unwrap_or("");
            if user.contains(',') || password.contains(',') {
                return Err("FreeRDP cannot use an RD Gateway login that contains a comma.".into());
            }
            gw.push_str(&format!(",u:{user}"));
            if !password.is_empty() {
                gw.push_str(&format!(",p:{password}"));
            }
        }
        gw.push_str(if o.gateway_detect == Some(true) { ",usage-method:detect" } else { ",usage-method:direct" });
        gw.push_str(if o.gateway_rpc == Some(true) { ",type:rpc" } else { ",type:auto" });
        line(&gw);
    }
    // Kerberos: FreeRDP negotiates it by itself; a KDC proxy is passed on.
    if o.auth.as_deref() == Some("kerberos") {
        if let Some(kdc) = o.kdc.as_deref().filter(|k| k.starts_with("https://") || k.starts_with("http://")) {
            if kdc.contains(',') {
                return Err("FreeRDP cannot use a KDC proxy URL with a comma.".into());
            }
            line(&format!("/kerberos:kdc-url:{kdc}"));
        }
    }
    let program = o.program.as_deref().map(str::trim).filter(|s| !s.is_empty());
    if let Some(program) = program.filter(|_| o.is_remote_app()) {
        // One argument of comma-separated key:value pairs, so no value may
        // hold a comma. `||alias` names a published RemoteApp.
        let args = o.app_args.as_deref().map(str::trim).filter(|s| !s.is_empty());
        let dir = o.work_dir.as_deref().map(str::trim).filter(|s| !s.is_empty());
        if [Some(program), args, dir].into_iter().flatten().any(|v| v.contains(',')) {
            return Err("FreeRDP cannot start a RemoteApp whose program, arguments or folder contain a comma.".into());
        }
        let mut app = format!("/app:program:{program}");
        if let Some(args) = args {
            app.push_str(",cmd:");
            app.push_str(args);
        }
        if let Some(dir) = dir {
            app.push_str(",workdir:");
            app.push_str(dir);
        }
        line(&app);
    } else if let Some(program) = program {
        line(&format!("/shell:{program}"));
        if let Some(dir) = o.work_dir.as_deref().map(str::trim).filter(|s| !s.is_empty()) {
            line(&format!("/shell-dir:{dir}"));
        }
    }
    Ok(args)
}

/// xfreerdp prompts on stdin, which the launcher closes after writing the
/// arguments. Let it validate trusted certificates without a console prompt.
/// An RDP certificate the user approved in IronRDP can also be used here.
fn x11_certificate_arg(saved: Option<&str>) -> String {
    let mut arg = "/cert:deny".to_owned();
    if let Some(digest) = saved
        .and_then(|saved| saved.strip_prefix("SHA256:"))
        .and_then(|digest| {
            base64::engine::general_purpose::STANDARD_NO_PAD
                .decode(digest)
                .ok()
        })
        .filter(|digest| digest.len() == 32)
    {
        arg.push_str(",fingerprint:sha256:");
        let hex: String = digest.iter().map(|byte| format!("{byte:02x}")).collect();
        arg.push_str(&hex);
    }
    arg
}

fn check_exit(status: std::io::Result<ExitStatus>, x11_client: bool) -> Result<(), String> {
    let status = status.map_err(|err| format!("Could not wait for FreeRDP: {err}"))?;
    // xfreerdp returns RDP disconnect and logoff reasons as exit codes.
    if status.success() || (x11_client && matches!(status.code(), Some(1 | 2 | 11 | 12))) {
        return Ok(());
    }
    tracing::warn!(exit_code = ?status.code(), x11_client, "FreeRDP session failed");
    // XF_EXIT_CONN_TLS_CONNECT_FAILED in the X11 client.
    if x11_client && status.code() == Some(143) {
        return Err("FreeRDP could not establish TLS. If the server uses a self-signed certificate, verify and save it in an IronRDP session, or select the FreeRDP SDL executable for graphical certificate prompts.".into());
    }
    Err(format!("FreeRDP exited with {status}. Check the server and certificate. For certificate prompts in a window, select the SDL client in Settings > Remote desktop."))
}

/// Keep cancellable launches owned by the app until the dialog receives
/// the success response and hands the process off to the external client.
pub(crate) type LaunchHandoffs = std::sync::Arc<
    std::sync::Mutex<std::collections::HashMap<uuid::Uuid, tokio::sync::oneshot::Sender<()>>>,
>;

#[tauri::command]
pub fn freerdp_finish_launch(
    state: tauri::State<'_, crate::state::AppState>,
    attempt_id: String,
    reservation: uuid::Uuid,
    accepted: bool,
) {
    if !accepted {
        let key = crate::ipc::connect_attempt::ConnectKind::Freerdp.key(&attempt_id);
        state.pending_connects.cancel_one(&key, reservation);
    }
    let handoff = state.freerdp_handoffs.lock().unwrap().remove(&reservation);
    if accepted {
        if let Some(handoff) = handoff {
            let _ = handoff.send(());
        }
    }
}

#[tauri::command]
pub async fn freerdp_launch(
    state: tauri::State<'_, AppState>,
    app_handle: tauri::AppHandle,
    params: FreerdpLaunchParams,
    session_id: String,
    on_failure: Channel<String>,
    attempt_id: Option<String>,
    reservation: Option<uuid::Uuid>,
) -> Result<(), String> {
    let id = attempt_id.unwrap_or_else(|| uuid::Uuid::new_v4().to_string());
    let key = crate::ipc::connect_attempt::ConnectKind::Freerdp.key(&id);
    let attempt = state.pending_connects.start(&key, reservation)?;
    attempt
        .run(launch(
            &state,
            &app_handle,
            params,
            session_id,
            on_failure,
            &attempt,
            reservation,
        ))
        .await
}

async fn launch(
    state: &crate::state::AppState,
    app_handle: &tauri::AppHandle,
    mut params: FreerdpLaunchParams,
    session_id: String,
    on_failure: Channel<String>,
    attempt: &crate::ipc::connect_attempt::Attempt<'_>,
    reservation: Option<uuid::Uuid>,
) -> Result<(), String> {
    let remote_app = params.rdp.as_ref().is_some_and(crate::rdp::options::RdpOptions::is_remote_app);
    let program = find_program(params.program.as_deref(), remote_app).ok_or_else(|| {
        "FreeRDP was not found. Install a FreeRDP 3 desktop client or set its executable in Settings > Remote desktop.".to_string()
    })?;

    let password = Zeroizing::new(if params.use_password_ref {
        let (stored, _) = stored_session_for_desktop(
            state,
            Some(&session_id),
            SessionKind::Rdp,
            &params.host,
            params.port,
            Some(&params.username),
            None,
        )
        .await?;
        if stored.domain != params.domain {
            return Err("The domain changed. Reload the session list and connect again.".into());
        }
        let reason = crate::pwmanager::Reason::Connect(stored.name.clone());
        crate::pwmanager::with_prompt(
            app_handle,
            reason,
            crate::pwmanager::resolve_to_string(state, desktop_ref(&stored)?),
        )
        .await?
    } else {
        params
            .password
            .take()
            .ok_or_else(|| "FreeRDP requires a password.".to_string())?
    });
    let x11_client = program
        .file_name()
        .and_then(|name| name.to_str())
        .is_some_and(|name| matches!(name, "xfreerdp" | "xfreerdp3"));
    let saved_fingerprint = x11_client
        .then(|| {
            crate::ssh::client::on_device_fingerprint(&format!(
                "rdp:{}:{}",
                params.host, params.port
            ))
        })
        .flatten();
    let certificate = x11_client.then(|| x11_certificate_arg(saved_fingerprint.as_deref()));
    let input = params.input(&password, certificate.as_deref())?;
    drop(password);

    tracing::info!(
        x11_client,
        saved_certificate = saved_fingerprint.is_some(),
        "Starting FreeRDP"
    );
    // Use an anonymous pipe. The OS process arguments contain only the flag
    // requesting stdin, and FreeRDP's output can include connection arguments.
    let mut child = spawn_client(program)?;

    let mut stdin = child
        .stdin
        .take()
        .ok_or("Could not open the FreeRDP input pipe.")?;
    let written =
        tokio::time::timeout(Duration::from_secs(5), stdin.write_all(input.as_bytes())).await;
    drop(stdin); // The client waits for EOF before parsing its arguments.
    drop(input);
    if !matches!(written, Ok(Ok(()))) {
        let _ = child.kill().await;
        tracing::warn!("Could not write to the FreeRDP connection pipe");
        return Err("Could not pass connection details to FreeRDP. Select a client that supports /args-from:stdin.".into());
    }

    // Report startup failures to the caller. Reap longer-lived sessions and
    // report any later failures without holding up the connection dialog.
    match tokio::time::timeout(Duration::from_millis(300), child.wait()).await {
        Ok(status) => check_exit(status, x11_client),
        Err(_) => {
            attempt.complete(|| {
                let handoffs = state.freerdp_handoffs.clone();
                let handoff = reservation.map(|reservation| {
                    let (tx, rx) = tokio::sync::oneshot::channel();
                    handoffs.lock().unwrap().insert(reservation, tx);
                    (reservation, rx)
                });
                tauri::async_runtime::spawn(async move {
                    if let Some(status) = wait_for_client(child, handoffs, handoff).await {
                        if let Err(error) = check_exit(status, x11_client) {
                            let _ = on_failure.send(error);
                        }
                    }
                });
            })
        }
    }
}

fn spawn_client(program: PathBuf) -> Result<tokio::process::Child, String> {
    Command::new(program)
        .arg("/args-from:stdin")
        .kill_on_drop(true)
        .stdin(Stdio::piped())
        .stdout(Stdio::null())
        .stderr(Stdio::null())
        .spawn()
        .map_err(|err| {
            tracing::warn!(os_error = ?err.raw_os_error(), "Could not start FreeRDP");
            format!("Could not start FreeRDP: {err}")
        })
}

async fn wait_for_client(
    mut child: tokio::process::Child,
    handoffs: LaunchHandoffs,
    handoff: Option<(uuid::Uuid, tokio::sync::oneshot::Receiver<()>)>,
) -> Option<std::io::Result<std::process::ExitStatus>> {
    if let Some((reservation, rx)) = handoff {
        let accepted = tokio::time::timeout(Duration::from_secs(30), rx).await;
        handoffs.lock().unwrap().remove(&reservation);
        if !matches!(accepted, Ok(Ok(()))) {
            return None; // Kill on drop before ownership was handed off.
        }
    }
    Some(child.wait().await)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[cfg(target_os = "linux")]
    #[tokio::test]
    async fn cancellation_reaps_a_process_waiting_for_handoff() {
        use std::os::unix::fs::PermissionsExt;
        let dir = tempfile::tempdir().unwrap();
        let program = dir.path().join("fake-rdp-client");
        std::fs::write(&program, "#!/bin/sh\nexec sleep 60\n").unwrap();
        std::fs::set_permissions(&program, std::fs::Permissions::from_mode(0o700)).unwrap();
        let child = spawn_client(program).unwrap();
        let proc_dir = PathBuf::from(format!("/proc/{}", child.id().unwrap()));
        let reservation = uuid::Uuid::new_v4();
        let handoffs = LaunchHandoffs::default();
        let (tx, rx) = tokio::sync::oneshot::channel();
        handoffs.lock().unwrap().insert(reservation, tx);
        handoffs.lock().unwrap().remove(&reservation);

        assert!(wait_for_client(child, handoffs, Some((reservation, rx))).await.is_none());
        tokio::time::timeout(Duration::from_secs(5), async {
            while proc_dir.exists() {
                tokio::time::sleep(Duration::from_millis(10)).await;
            }
        }).await.unwrap();
    }

    fn params() -> FreerdpLaunchParams {
        serde_json::from_value(serde_json::json!({
            "host": "::1",
            "port": 3390,
            "username": "Example User",
            "domain": "EXAMPLE",
            "usePasswordRef": false,
            "clipboard": "text",
            "graphicsPipeline": true
        }))
        .unwrap()
    }

    #[test]
    fn prepares_one_argument_per_line_with_ipv6_and_clipboard_policy() {
        let input = params().input("example secret", None).unwrap();
        assert_eq!(
            input.lines().collect::<Vec<_>>(),
            [
                "/v:[::1]:3390",
                "/u:Example User",
                "/dynamic-resolution",
                "/d:EXAMPLE",
                "/gfx",
                "/clipboard:files-to:off",
                "/p:example secret",
            ],
        );
    }

    #[test]
    fn passes_session_rdp_settings() {
        let mut session = params();
        session.graphics_pipeline = false;
        session.domain = None;
        session.rdp = Some(crate::rdp::options::RdpOptions {
            resolution: Some("1280x720".into()),
            color_depth: Some(16),
            keyboard_layout: Some(0x0405),
            performance: Some("fast".into()),
            admin: Some(true),
            program: Some("notepad.exe".into()),
            ..Default::default()
        });
        let input = session.input("example", None).unwrap();
        let lines: Vec<_> = input.lines().collect();
        assert_eq!(&lines[2..4], ["/size:1280x720", "/smart-sizing"]);
        for arg in ["/bpp:16", "/kbd:layout:0x00000405", "-wallpaper", "/admin", "/shell:notepad.exe"] {
            assert!(lines.contains(&arg), "{arg} missing");
        }
        assert!(!lines.contains(&"/dynamic-resolution"));

        session.rdp.as_mut().unwrap().remote_app = Some(true);
        session.rdp.as_mut().unwrap().app_args = Some("C:\\notes.txt".into());
        let input = session.input("example", None).unwrap();
        assert!(input.lines().any(|l| l == "/app:program:notepad.exe,cmd:C:\\notes.txt"));
        assert!(!input.lines().any(|l| l.starts_with("/shell")));
        session.rdp.as_mut().unwrap().app_args = Some("a,b".into());
        assert!(session.input("example", None).is_err());

        session.rdp.as_mut().unwrap().app_args = None;
        session.rdp.as_mut().unwrap().program = Some("x\n/cert:ignore".into());
        assert!(session.input("example", None).is_err());
    }

    #[test]
    fn gateway_switch() {
        let o = crate::rdp::options::RdpOptions { gateway: Some("gw.example.com".into()), gateway_detect: Some(true), ..Default::default() };
        assert!(freerdp_option_args(&o).unwrap().contains("/gateway:g:gw.example.com:443,usage-method:detect,type:auto\n"));
        let o = crate::rdp::options::RdpOptions { gateway_user: Some("a,b".into()), ..o };
        assert!(freerdp_option_args(&o).is_err());
        let mut session = params();
        session.rdp = Some(crate::rdp::options::RdpOptions { gateway: Some("gw.example.com".into()), gateway_user: Some("u".into()), gateway_password: Some("p\n/cert:ignore".into()), ..Default::default() });
        assert!(session.input("example", None).is_err());
    }

    #[test]
    fn rejects_line_breaks_and_nul_in_connection_fields() {
        assert!(params().input("example\r\n/cert:ignore", None).is_err());
        assert!(params().input("example\0", None).is_err());
        let mut session = params();
        session.username = "user\n+drives".into();
        assert!(session.input("example", None).is_err());
    }

    #[test]
    fn x11_accepts_saved_sha256_certificates_and_disables_console_prompts() {
        assert_eq!(x11_certificate_arg(None), "/cert:deny");
        assert_eq!(x11_certificate_arg(Some("SHA256:YQ")), "/cert:deny");
        let pin = format!(
            "SHA256:{}",
            base64::engine::general_purpose::STANDARD_NO_PAD.encode([0xca; 32])
        );
        let policy = x11_certificate_arg(Some(&pin));
        assert_eq!(
            policy,
            format!("/cert:deny,fingerprint:sha256:{}", "ca".repeat(32))
        );
        let input = params().input("dummy", Some(&policy)).unwrap();
        assert!(input.lines().any(|argument| argument == policy));
    }
}
