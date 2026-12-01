//! Native shortcut capture is owned by the UI thread and scoped to one window.
//! GTK routes grabbed keys through WebKit. Windows and macOS deliver physical
//! keys from their native callbacks to the same input queue as canvas events.

use std::cell::RefCell;

use serde::{Deserialize, Serialize};
use tauri::{ipc::Channel, WebviewWindow};

#[cfg(any(target_os = "macos", target_os = "windows", test))]
mod key_routes;
#[cfg(target_os = "linux")]
mod linux;
#[cfg(target_os = "macos")]
mod macos;
#[cfg(target_os = "windows")]
mod windows;

#[cfg(target_os = "linux")]
use linux as platform;
#[cfg(target_os = "macos")]
use macos as platform;
#[cfg(target_os = "windows")]
use windows as platform;

#[derive(Clone, Copy, Deserialize, PartialEq, Eq)]
#[serde(rename_all = "snake_case")]
pub enum Protocol {
    Rdp,
    Vnc,
}

#[derive(Clone, Serialize)]
#[serde(tag = "type", rename_all = "snake_case")]
pub enum Event {
    #[cfg(any(target_os = "windows", target_os = "macos"))]
    Key {
        scancode: u8,
        extended: bool,
        release: bool,
    },
    Released,
}

struct Capture {
    window: String,
    token: String,
    events: Channel<Event>,
    _grab: platform::Grab,
}

thread_local! {
    static CAPTURE: RefCell<Option<Capture>> = const { RefCell::new(None) };
}

fn start(
    window: &WebviewWindow,
    protocol: Protocol,
    token: String,
    events: Channel<Event>,
) -> Result<(), String> {
    if !window.is_focused().map_err(|e| e.to_string())? {
        return Err("The remote desktop window must be focused.".into());
    }
    CAPTURE.with_borrow_mut(|current| {
        if current.is_some() {
            return Err("A window already has keyboard capture.".into());
        }
        let grab = platform::Grab::start(window, protocol, &events)?;
        *current = Some(Capture {
            window: window.label().to_owned(),
            token,
            events,
            _grab: grab,
        });
        Ok(())
    })
}

pub fn stop(window: &str, token: Option<&str>) {
    let capture = CAPTURE.with_borrow_mut(|current| {
        if current.as_ref().is_some_and(|capture| {
            capture.window == window && token.is_none_or(|token| capture.token == token)
        }) {
            current.take()
        } else {
            None
        }
    });
    if let Some(Capture { events, _grab, .. }) = capture {
        drop(_grab);
        let _ = events.send(Event::Released);
    }
}

#[tauri::command]
pub async fn desktop_shortcut_capture(
    window: WebviewWindow,
    state: tauri::State<'_, crate::state::AppState>,
    id: String,
    protocol: Protocol,
    token: String,
    on_event: Channel<Event>,
) -> Result<(), String> {
    let running = match protocol {
        Protocol::Rdp => state.rdp_manager.lock().await.running(&id),
        Protocol::Vnc => state.vnc_manager.lock().await.running(&id),
    };
    if !running {
        return Err("The remote desktop is no longer connected.".into());
    }
    on_ui_thread(window, move |window| {
        start(window, protocol, token, on_event)
    })
    .await
}

#[tauri::command]
pub async fn desktop_release_shortcuts(window: WebviewWindow, token: String) -> Result<(), String> {
    on_ui_thread(window, move |window| {
        stop(window.label(), Some(&token));
        Ok(())
    })
    .await
}

async fn on_ui_thread(
    window: WebviewWindow,
    action: impl FnOnce(&WebviewWindow) -> Result<(), String> + Send + 'static,
) -> Result<(), String> {
    let (result, wait) = tokio::sync::oneshot::channel();
    let target = window.clone();
    window
        .run_on_main_thread(move || {
            let _ = result.send(action(&target));
        })
        .map_err(|e| e.to_string())?;
    wait.await.map_err(|e| e.to_string())?
}
