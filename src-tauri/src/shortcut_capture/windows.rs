use std::cell::RefCell;

use tauri::{ipc::Channel, WebviewWindow};
use windows::Win32::{
    Foundation::{HWND, LPARAM, LRESULT, WPARAM},
    System::LibraryLoader::GetModuleHandleW,
    UI::{
        Input::KeyboardAndMouse::{
            GetAsyncKeyState, VIRTUAL_KEY, VK_CAPITAL, VK_CONTROL, VK_ESCAPE, VK_F4, VK_LMENU,
            VK_LWIN, VK_NUMLOCK, VK_PACKET, VK_PAUSE, VK_RMENU, VK_RWIN, VK_SCROLL, VK_SNAPSHOT,
            VK_SPACE, VK_TAB,
        },
        WindowsAndMessaging::{
            CallNextHookEx, GetForegroundWindow, SetWindowsHookExW, UnhookWindowsHookEx, HHOOK,
            KBDLLHOOKSTRUCT, LLKHF_ALTDOWN, LLKHF_EXTENDED, LLKHF_UP, WH_KEYBOARD_LL,
        },
    },
};

use super::{key_routes::KeyRoutes, Event, Protocol};

thread_local! {
    static TARGET: RefCell<Option<Target>> = const { RefCell::new(None) };
}

struct Target {
    hwnd: HWND,
    events: Channel<Event>,
    // For VNC, leave ordinary text, IME and AltGr on the WebView input path.
    // Keep ownership of any intercepted key until it comes up.
    vnc_routes: Option<KeyRoutes>,
}

impl Target {
    fn key(&mut self, key: &KBDLLHOOKSTRUCT) -> bool {
        let vk = VIRTUAL_KEY(key.vkCode as u16);
        // Let the host update its own lock state. The canvas handles lock keys
        // and text-service input.
        if matches!(
            vk,
            VK_CAPITAL | VK_NUMLOCK | VK_SCROLL | VK_PAUSE | VK_PACKET
        ) {
            return false;
        }
        let (scancode, extended) = if vk == VK_SNAPSHOT {
            (0x37, true)
        } else if (1..=0x7f).contains(&key.scanCode) {
            (key.scanCode as u8, key.flags.contains(LLKHF_EXTENDED))
        } else {
            return false;
        };
        let release = key.flags.contains(LLKHF_UP);
        let scan = usize::from(scancode) | if extended { 0x80 } else { 0 };
        if let Some(routes) = &mut self.vnc_routes {
            if !routes.native(scan, release, |routes| is_vnc_shortcut(key, vk, routes)) {
                return false;
            }
        }
        self.events
            .send(Event::Key {
                scancode,
                extended,
                release,
            })
            .is_ok()
    }
}

fn is_vnc_shortcut(key: &KBDLLHOOKSTRUCT, vk: VIRTUAL_KEY, routes: &KeyRoutes) -> bool {
    if matches!(vk, VK_LWIN | VK_RWIN | VK_SNAPSHOT)
        || routes.intercepted(0xdb)
        || routes.intercepted(0xdc)
    {
        return true;
    }
    // Read other keys only. Windows updates the current key's async state
    // after the hook. Right Alt plus Control can be the layout's AltGr.
    let down = |key: VIRTUAL_KEY| unsafe { GetAsyncKeyState(i32::from(key.0)) < 0 };
    if vk == VK_ESCAPE && down(VK_CONTROL) {
        return true;
    }
    matches!(vk, VK_TAB | VK_F4 | VK_ESCAPE | VK_SPACE)
        && key.flags.contains(LLKHF_ALTDOWN)
        && (down(VK_LMENU) || !down(VK_RMENU) || !down(VK_CONTROL))
}

pub(super) struct Grab(HHOOK);

impl Grab {
    pub(super) fn start(
        window: &WebviewWindow,
        protocol: Protocol,
        events: &Channel<Event>,
    ) -> Result<Self, String> {
        // Tauri returns its 0.62 HWND. The native hook uses our Win32 binding.
        let hwnd = HWND(window.hwnd().map_err(|e| e.to_string())?.0);
        // The hook runs on the installing thread, which already pumps messages.
        let hook = unsafe {
            let module = GetModuleHandleW(None).map_err(|e| e.to_string())?;
            SetWindowsHookExW(WH_KEYBOARD_LL, Some(keyboard), Some(module.into()), 0)
                .map_err(|e| e.to_string())?
        };
        TARGET.with_borrow_mut(|target| {
            *target = Some(Target {
                hwnd,
                events: events.clone(),
                vnc_routes: (protocol == Protocol::Vnc).then(KeyRoutes::default),
            });
        });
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
            let Ok(mut target) = target.try_borrow_mut() else {
                return false;
            };
            target.as_mut().is_some_and(|target| {
                (unsafe { GetForegroundWindow() == target.hwnd }) && target.key(key)
            })
        });
        if handled {
            return LRESULT(1);
        }
    }
    unsafe { CallNextHookEx(None, code, wparam, lparam) }
}
