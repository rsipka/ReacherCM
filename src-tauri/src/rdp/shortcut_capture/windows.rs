use std::cell::RefCell;

use tauri::{ipc::Channel, WebviewWindow};
use windows::Win32::{
    Foundation::{HWND, LPARAM, LRESULT, WPARAM},
    System::LibraryLoader::GetModuleHandleW,
    UI::{
        Input::KeyboardAndMouse::{
            VK_CAPITAL, VK_NUMLOCK, VK_PACKET, VK_PAUSE, VK_SCROLL, VK_SNAPSHOT,
        },
        WindowsAndMessaging::{
            CallNextHookEx, GetForegroundWindow, SetWindowsHookExW, UnhookWindowsHookEx, HHOOK,
            KBDLLHOOKSTRUCT, LLKHF_EXTENDED, LLKHF_UP, WH_KEYBOARD_LL,
        },
    },
};

use super::Event;

thread_local! {
    static TARGET: RefCell<Option<(HWND, Channel<Event>)>> = const { RefCell::new(None) };
}

pub(super) struct Grab(HHOOK);

impl Grab {
    pub(super) fn start(window: &WebviewWindow, events: &Channel<Event>) -> Result<Self, String> {
        let hwnd = window.hwnd().map_err(|e| e.to_string())?;
        // The hook runs on the installing thread, which already pumps messages.
        let hook = unsafe {
            let module = GetModuleHandleW(None).map_err(|e| e.to_string())?;
            SetWindowsHookExW(WH_KEYBOARD_LL, Some(keyboard), Some(module.into()), 0)
                .map_err(|e| e.to_string())?
        };
        TARGET.with_borrow_mut(|target| *target = Some((hwnd, events.clone())));
        Ok(Self(hook))
    }
}

impl Drop for Grab {
    fn drop(&mut self) {
        TARGET.with_borrow_mut(|target| *target = None);
        // Even if Windows already removed the hook, there is no target left.
        let _ = unsafe { UnhookWindowsHookEx(self.0) };
    }
}

unsafe extern "system" fn keyboard(code: i32, wparam: WPARAM, lparam: LPARAM) -> LRESULT {
    if code == 0 {
        // WH_KEYBOARD_LL supplies a KBDLLHOOKSTRUCT for HC_ACTION.
        let key = unsafe { &*(lparam.0 as *const KBDLLHOOKSTRUCT) };
        let handled = TARGET.with(|target| {
            let Ok(target) = target.try_borrow() else {
                return false;
            };
            let Some((hwnd, events)) = target.as_ref() else {
                return false;
            };
            if unsafe { GetForegroundWindow() } != *hwnd {
                return false;
            }
            // Let the host update its own lock state. The canvas already
            // handles lock-key forwarding and synchronizes the result.
            let vk = key.vkCode as u16;
            if [
                VK_CAPITAL.0,
                VK_NUMLOCK.0,
                VK_SCROLL.0,
                VK_PAUSE.0,
                VK_PACKET.0,
            ]
            .contains(&vk)
            {
                return false;
            }
            let (scancode, extended) = if vk == VK_SNAPSHOT.0 {
                (0x37, true)
            } else if (1..=0x7f).contains(&key.scanCode) {
                (key.scanCode as u8, key.flags.contains(LLKHF_EXTENDED))
            } else {
                // A text-service event (VK_PACKET) has no physical key.
                return false;
            };
            events
                .send(Event::Key {
                    scancode,
                    extended,
                    release: key.flags.contains(LLKHF_UP),
                })
                .is_ok()
        });
        if handled {
            return LRESULT(1);
        }
    }
    unsafe { CallNextHookEx(None, code, wparam, lparam) }
}
