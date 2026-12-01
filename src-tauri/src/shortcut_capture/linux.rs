use gtk::gdk::{GrabStatus, Seat, SeatCapabilities};
use gtk::prelude::*;
use tauri::{ipc::Channel, WebviewWindow};

pub(super) struct Grab(Seat);

impl Grab {
    pub(super) fn start(
        window: &WebviewWindow,
        _: super::Protocol,
        _: &Channel<super::Event>,
    ) -> Result<Self, String> {
        let window = window.gtk_window().map_err(|e| e.to_string())?;
        let surface = window.window().ok_or("The RDP window is not mapped.")?;
        let seat = surface
            .display()
            .default_seat()
            .ok_or("No keyboard seat is available.")?;
        // GTK3 uses the Wayland shortcuts inhibitor for a keyboard-only
        // grab on a toplevel. On X11 it grabs the keyboard device.
        let status = seat.grab(&surface, SeatCapabilities::KEYBOARD, true, None, None, None);
        if status != GrabStatus::Success {
            return Err(format!("The keyboard grab failed ({status:?})."));
        }
        Ok(Self(seat))
    }
}

impl Drop for Grab {
    fn drop(&mut self) {
        self.0.ungrab();
    }
}
