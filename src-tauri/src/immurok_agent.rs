//! Dedicated SSH transport. Never fall back to another agent for an Immurok pin.

#[cfg(any(target_os = "linux", test))]
fn linux_path(socket: Option<&str>, runtime: Option<&str>) -> std::path::PathBuf {
    fn first(value: &str) -> Option<&str> {
        value
            .split(':')
            .map(str::trim)
            .find(|entry| !entry.is_empty())
    }
    if let Some(path) = socket.and_then(first) {
        return path.into();
    }
    let dir = runtime.and_then(first).unwrap_or("/run/immurok");
    std::path::Path::new(dir).join("agent.sock")
}

#[cfg(any(target_os = "macos", test))]
fn mac_path(home: &std::path::Path) -> std::path::PathBuf {
    home.join(".immurok").join("agent.sock")
}

#[cfg(target_os = "linux")]
pub(crate) async fn connect() -> Option<tokio::net::UnixStream> {
    let path = linux_path(
        std::env::var("IMMUROK_AGENT_SOCKET").ok().as_deref(),
        std::env::var("IMMUROK_RUNTIME_DIR").ok().as_deref(),
    );
    tokio::net::UnixStream::connect(path).await.ok()
}

#[cfg(target_os = "macos")]
pub(crate) async fn connect() -> Option<tokio::net::UnixStream> {
    let path = mac_path(&dirs::home_dir()?);
    tokio::net::UnixStream::connect(path).await.ok()
}

#[cfg(any(windows, test))]
fn matches_service(server: u32, running_service: Option<u32>) -> bool {
    server != 0 && running_service == Some(server)
}

#[cfg(windows)]
pub(crate) fn service_pid() -> Option<u32> {
    use std::ptr::{from_mut, null};
    use windows_sys::Win32::System::Services::*;

    // SAFETY: handles are checked before use and closed once, the service name
    // is NUL terminated, and the status buffer matches SC_STATUS_PROCESS_INFO.
    unsafe {
        let manager = OpenSCManagerW(null(), null(), SC_MANAGER_CONNECT);
        if manager.is_null() {
            return None;
        }
        let service = OpenServiceW(
            manager,
            windows_sys::w!("ImmurokService"),
            SERVICE_QUERY_STATUS,
        );
        CloseServiceHandle(manager);
        if service.is_null() {
            return None;
        }
        let mut status = SERVICE_STATUS_PROCESS::default();
        let mut needed = 0;
        let ok = QueryServiceStatusEx(
            service,
            SC_STATUS_PROCESS_INFO,
            from_mut(&mut status).cast(),
            std::mem::size_of_val(&status) as u32,
            &mut needed,
        );
        CloseServiceHandle(service);
        (ok != 0 && status.dwCurrentState == SERVICE_RUNNING).then_some(status.dwProcessId)
    }
}

#[cfg(windows)]
pub(crate) async fn connect() -> Option<tokio::net::windows::named_pipe::NamedPipeClient> {
    verified_pipe(r"\\.\pipe\openssh-ssh-agent").await
}

// Both the shared SSH pipe and the companion CLI must belong to the running
// service. Check the opened handle before sending any command.
#[cfg(windows)]
pub(crate) async fn verified_pipe(
    path: &'static str,
) -> Option<tokio::net::windows::named_pipe::NamedPipeClient> {
    use std::os::windows::io::AsRawHandle;
    use tokio::net::windows::named_pipe::ClientOptions;
    use windows_sys::Win32::System::Pipes::GetNamedPipeServerProcessId;

    let pipe = ClientOptions::new().open(path).ok()?;
    let mut server = 0;
    // SAFETY: pipe owns a live handle and server is a writable ULONG.
    if unsafe { GetNamedPipeServerProcessId(pipe.as_raw_handle(), &mut server) } == 0 {
        return None;
    }
    let pid = tokio::task::spawn_blocking(service_pid).await.ok()?;
    matches_service(server, pid).then_some(pipe)
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::path::Path;

    #[test]
    fn mac_agent_is_relative_to_the_local_home() {
        let home = Path::new("/Users/Test User");
        assert_eq!(mac_path(home), home.join(".immurok/agent.sock"));
    }

    #[test]
    fn windows_shared_pipe_must_belong_to_running_immurok() {
        assert!(matches_service(42, Some(42)));
        assert!(!matches_service(41, Some(42)));
        assert!(!matches_service(42, None));
        assert!(!matches_service(0, Some(0)));
    }

    #[test]
    fn linux_override_order_and_empty_entries() {
        assert_eq!(
            linux_path(None, None),
            Path::new("/run/immurok").join("agent.sock")
        );
        assert_eq!(
            linux_path(Some("  :  /tmp/my key.sock  :/ignored"), Some("/ignored")),
            Path::new("/tmp/my key.sock")
        );
        assert_eq!(
            linux_path(Some(" :\t"), Some("  : /run/test  :/ignored")),
            Path::new("/run/test").join("agent.sock")
        );
    }
}
