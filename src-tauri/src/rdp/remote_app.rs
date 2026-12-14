//! RemoteApp (RAIL): a session that shows one program's windows rather than
//! a whole desktop.
//!
//! The windows are drawn by the server into the session's picture at their
//! own places, over an empty background, so the panel shows them as it shows
//! a desktop and input goes where it always goes. What this adds is the
//! window list the server keeps the client informed of, which the panel shows
//! as a row of buttons (there is no remote taskbar to bring back a minimised
//! window), and the commands those buttons send.
//!
//! The client does not offer local move and resize, so dragging a window is
//! done by the server, inside the picture, as on a desktop.

use ironrdp_client::rdp::RdpInputSender;
use ironrdp_rail::pdu::{ActivatePdu, ExecutePdu, SystemCommand, SystemCommandPdu};

use super::options::RdpOptions;

pub use super::rail_windows::{launch_error, RailWindow, Windows};

/// The launch request for the session's program, if it is a RemoteApp.
pub fn execute(options: Option<&RdpOptions>) -> Option<ExecutePdu> {
    let o = options.filter(|o| o.is_remote_app())?;
    Some(ExecutePdu {
        flags: 0,
        executable: o.program.as_deref()?.trim().to_string(),
        working_directory: o.work_dir.as_deref().map(str::trim).unwrap_or_default().to_string(),
        arguments: o.app_args.as_deref().map(str::trim).unwrap_or_default().to_string(),
    })
}

/// A window button's command.
pub fn send_command(input: &RdpInputSender, window_id: u32, command: &str) -> Result<(), String> {
    use ironrdp_client::rail::RailInputEvent;
    let system = |command| RailInputEvent::SystemCommand(SystemCommandPdu { window_id, command });
    let event = match command {
        "activate" => RailInputEvent::Activate(ActivatePdu { window_id, enabled: true }),
        "close" => system(SystemCommand::Close),
        "minimize" => system(SystemCommand::Minimize),
        "maximize" => system(SystemCommand::Maximize),
        "restore" => system(SystemCommand::Restore),
        other => return Err(format!("unknown window command {other}")),
    };
    input.try_send_rail_input(event).map_err(|e| e.to_string())
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn launch_request_only_for_a_remote_app() {
        let plain = RdpOptions { program: Some("notepad".into()), ..Default::default() };
        assert!(execute(Some(&plain)).is_none());
        let app = RdpOptions { remote_app: Some(true), app_args: Some(" a.txt ".into()), ..plain };
        let pdu = execute(Some(&app)).unwrap();
        assert_eq!((pdu.executable.as_str(), pdu.arguments.as_str()), ("notepad", "a.txt"));
    }
}
