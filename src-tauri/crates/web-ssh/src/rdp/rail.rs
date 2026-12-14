//! RemoteApp (RAIL) inside the tab, as the app shows it there: the server
//! draws the program's windows into the session's picture over an empty
//! background, and the tab adds a row of the windows (there is no remote
//! taskbar to bring back a minimised one) with their commands.
//!
//! The channel and the window row are the app's own code, shared.

use ironrdp_rail::pdu::{ActivatePdu, ExecutePdu, SystemCommand, SystemCommandPdu};

/// The RAIL channel the app uses (vendored IronRDP client).
#[path = "../../../../vendor/ironrdp-client/src/rail.rs"]
#[allow(dead_code, clippy::all)]
mod client;
/// The app's window row (`src-tauri/src/rdp/rail_windows.rs`).
#[path = "../../../../src/rdp/rail_windows.rs"]
#[allow(dead_code)]
mod windows;

pub(super) use client::{RailClient, RailEvent, RailInputEvent};
pub(super) use windows::{launch_error, Windows};

/// The launch request for a RemoteApp session's program.
pub(super) fn execute(program: Option<&str>, work_dir: Option<&str>, args: Option<&str>) -> Option<ExecutePdu> {
    let program = program.map(str::trim).filter(|p| !p.is_empty())?;
    Some(ExecutePdu {
        flags: 0,
        executable: program.to_string(),
        working_directory: work_dir.map(str::trim).unwrap_or_default().to_string(),
        arguments: args.map(str::trim).unwrap_or_default().to_string(),
    })
}

/// A window button's command, as the app's.
pub(super) fn command(window_id: u32, command: &str) -> Option<RailInputEvent> {
    let system = |command| RailInputEvent::SystemCommand(SystemCommandPdu { window_id, command });
    Some(match command {
        "activate" => RailInputEvent::Activate(ActivatePdu { window_id, enabled: true }),
        "close" => system(SystemCommand::Close),
        "minimize" => system(SystemCommand::Minimize),
        "maximize" => system(SystemCommand::Maximize),
        "restore" => system(SystemCommand::Restore),
        _ => return None,
    })
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn launch_and_commands() {
        let pdu = execute(Some(" notepad "), None, Some(" a.txt ")).unwrap();
        assert_eq!((pdu.executable.as_str(), pdu.arguments.as_str()), ("notepad", "a.txt"));
        assert!(execute(Some("  "), None, None).is_none());
        assert!(matches!(command(5, "activate"), Some(RailInputEvent::Activate(_))));
        assert!(command(5, "fly").is_none());
    }
}
