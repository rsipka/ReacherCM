use std::cell::RefCell;
use std::ffi::c_void;
use std::ptr;

use objc2::MainThreadMarker;
use objc2_app_kit::NSApplication;
use tauri::{ipc::Channel, WebviewWindow};

use super::{key_routes::KeyRoutes, Event, Protocol};

type NativeRef = *mut c_void;
type TapCallback = unsafe extern "C" fn(NativeRef, u32, NativeRef, NativeRef) -> NativeRef;

#[link(name = "CoreGraphics", kind = "framework")]
unsafe extern "C" {
    fn CGEventTapCreate(
        location: u32,
        placement: u32,
        options: u32,
        mask: u64,
        callback: TapCallback,
        user_info: NativeRef,
    ) -> NativeRef;
    fn CGEventTapEnable(tap: NativeRef, enabled: bool);
    fn CGEventGetFlags(event: NativeRef) -> u64;
    fn CGEventGetIntegerValueField(event: NativeRef, field: u32) -> i64;
}

#[link(name = "CoreFoundation", kind = "framework")]
unsafe extern "C" {
    static kCFRunLoopCommonModes: NativeRef;
    fn CFMachPortCreateRunLoopSource(
        allocator: NativeRef,
        port: NativeRef,
        order: isize,
    ) -> NativeRef;
    fn CFMachPortInvalidate(port: NativeRef);
    fn CFRunLoopGetMain() -> NativeRef;
    fn CFRunLoopAddSource(run_loop: NativeRef, source: NativeRef, mode: NativeRef);
    fn CFRunLoopSourceInvalidate(source: NativeRef);
    fn CFRelease(value: *const c_void);
}

const SESSION_TAP: u32 = 1;
const HEAD_INSERT: u32 = 0;
const ACTIVE_FILTER: u32 = 0;
const KEY_DOWN: u32 = 10;
const KEY_UP: u32 = 11;
const FLAGS_CHANGED: u32 = 12;
const TAP_DISABLED_BY_TIMEOUT: u32 = 0xffff_fffe;
const TAP_DISABLED_BY_USER_INPUT: u32 = 0xffff_ffff;
const KEYBOARD_EVENT_KEYCODE: u32 = 9;
const TAB: usize = 0x30;
const LEFT_COMMAND: usize = 0x37;
const RIGHT_COMMAND: usize = 0x36;

thread_local! {
    static TARGET: RefCell<Option<Target>> = const { RefCell::new(None) };
}

pub(super) struct Grab {
    tap: NativeRef,
    source: NativeRef,
}

impl Grab {
    pub(super) fn start(
        window: &WebviewWindow,
        protocol: Protocol,
        events: &Channel<Event>,
    ) -> Result<Self, String> {
        let window = window.ns_window().map_err(|e| e.to_string())? as usize;
        let mask = (1 << KEY_DOWN) | (1 << KEY_UP) | (1 << FLAGS_CHANGED);
        // The active session tap can suppress macOS shortcuts before the app
        // switcher or application menu handles them. Its source runs on the UI thread.
        unsafe {
            let tap = CGEventTapCreate(
                SESSION_TAP,
                HEAD_INSERT,
                ACTIVE_FILTER,
                mask,
                keyboard,
                ptr::null_mut(),
            );
            if tap.is_null() {
                return Err("macos_accessibility".into());
            }
            let source = CFMachPortCreateRunLoopSource(ptr::null_mut(), tap, 0);
            if source.is_null() {
                CFMachPortInvalidate(tap);
                CFRelease(tap);
                return Err("Could not create the keyboard event source.".into());
            }
            TARGET.with_borrow_mut(|target| {
                *target = Some(Target::new(window, protocol, events.clone()))
            });
            CFRunLoopAddSource(CFRunLoopGetMain(), source, kCFRunLoopCommonModes);
            CGEventTapEnable(tap, true);
            Ok(Self { tap, source })
        }
    }
}

impl Drop for Grab {
    fn drop(&mut self) {
        TARGET.with_borrow_mut(|target| *target = None);
        unsafe {
            CGEventTapEnable(self.tap, false);
            CFRunLoopSourceInvalidate(self.source);
            CFMachPortInvalidate(self.tap);
            CFRelease(self.source);
            CFRelease(self.tap);
        }
    }
}

unsafe extern "C" fn keyboard(
    _: NativeRef,
    kind: u32,
    event: NativeRef,
    _: NativeRef,
) -> NativeRef {
    let Some(main_thread) = MainThreadMarker::new() else {
        return event;
    };
    let application = NSApplication::sharedApplication(main_thread);
    let handled = TARGET.with(|target| {
        let Ok(mut target) = target.try_borrow_mut() else {
            return false;
        };
        let Some(target) = target.as_mut() else {
            return false;
        };
        if matches!(kind, TAP_DISABLED_BY_TIMEOUT | TAP_DISABLED_BY_USER_INPUT) {
            let _ = target.events.send(Event::Released);
            return false;
        }
        if !application.isActive()
            || application
                .keyWindow()
                .as_deref()
                .map(|window| std::ptr::from_ref(window) as usize)
                != Some(target.window)
        {
            return false;
        }
        let key = unsafe { CGEventGetIntegerValueField(event, KEYBOARD_EVENT_KEYCODE) } as usize;
        let flags = unsafe { CGEventGetFlags(event) };
        let release = match kind {
            KEY_DOWN => false,
            KEY_UP => true,
            FLAGS_CHANGED => {
                let Some(mask) = modifier_mask(key) else {
                    // Caps Lock, Fn and other host-managed modifier events.
                    return false;
                };
                flags & mask == 0
            }
            _ => return false,
        };
        target.forward(key, release)
    });
    if handled {
        ptr::null_mut()
    } else {
        event
    }
}

// CoreGraphics' device-specific modifier flags distinguish the two sides.
fn modifier_mask(key: usize) -> Option<u64> {
    Some(match key {
        LEFT_COMMAND => 0x0008,
        RIGHT_COMMAND => 0x0010,
        0x38 => 0x0002, // Left Shift
        0x3c => 0x0004, // Right Shift
        0x3a => 0x0020, // Left Option
        0x3d => 0x0040, // Right Option
        0x3b => 0x0001, // Left Control
        0x3e => 0x2000, // Right Control
        _ => return None,
    })
}

struct Target {
    window: usize,
    events: Channel<Event>,
    command_down: u8,
    command_sent: u8,
    switching: bool,
    vnc_routes: Option<KeyRoutes>,
}

impl Target {
    fn new(window: usize, protocol: Protocol, events: Channel<Event>) -> Self {
        Self {
            window,
            events,
            command_down: 0,
            command_sent: 0,
            switching: false,
            vnc_routes: (protocol == Protocol::Vnc).then(KeyRoutes::default),
        }
    }

    fn send(&self, scan: u8, release: bool) -> bool {
        self.events
            .send(Event::Key {
                scancode: scan & 0x7f,
                extended: scan & 0x80 != 0,
                release,
            })
            .is_ok()
    }

    fn forward(&mut self, key: usize, release: bool) -> bool {
        // Command shortcuts need the tap. Ordinary VNC typing, including
        // characters produced with Option, keeps its normal WebView path.
        if let Some(routes) = &mut self.vnc_routes {
            if !routes.native(key, release, |_| {
                matches!(key, LEFT_COMMAND | RIGHT_COMMAND)
                    || self.command_down != 0 && modifier_mask(key).is_none()
            }) {
                return false;
            }
        }
        self.key(key, release)
    }

    fn key(&mut self, key: usize, release: bool) -> bool {
        if let Some(side) = [LEFT_COMMAND, RIGHT_COMMAND]
            .iter()
            .position(|&command| key == command)
        {
            let bit = 1 << side;
            let scan = 0xdb + side as u8;
            if !release {
                // Delay Command so Cmd+Tab can become Alt+Tab without first
                // tapping the Windows key and opening the guest's Start menu.
                self.command_down |= bit;
            } else if self.command_down & bit != 0 {
                self.command_down &= !bit;
                if self.switching {
                    if self.command_down == 0 {
                        self.switching = false;
                        self.send(0x38, true);
                    }
                } else {
                    if self.command_sent & bit == 0 {
                        self.send(scan, false);
                    }
                    self.command_sent &= !bit;
                    self.send(scan, true);
                }
            }
            return true;
        }

        let Some(&scan) = SCANCODES.get(key).filter(|&&scan| scan != 0) else {
            return false;
        };
        if !release && self.command_down != 0 && !self.switching {
            if key == TAB {
                for side in 0..2 {
                    if self.command_sent & (1 << side) != 0 {
                        self.send(0xdb + side, true);
                    }
                }
                self.command_sent = 0;
                self.switching = self.send(0x38, false);
            } else if modifier_mask(key).is_none() {
                for side in 0..2 {
                    let bit = 1 << side;
                    if self.command_down & bit != 0
                        && self.command_sent & bit == 0
                        && self.send(0xdb + side, false)
                    {
                        self.command_sent |= bit;
                    }
                }
            }
        }
        self.send(scan, release)
    }
}

// Apple virtual key positions (HIToolbox Events.h) to PC set-1 scancodes.
// The high bit denotes the E0 prefix. Unmapped keys stay with macOS/WebKit.
const SCANCODES: [u8; 128] = [
    0x1e, 0x1f, 0x20, 0x21, 0x23, 0x22, 0x2c, 0x2d, 0x2e, 0x2f, 0x56, 0x30, 0x10, 0x11, 0x12, 0x13,
    0x15, 0x14, 0x02, 0x03, 0x04, 0x05, 0x07, 0x06, 0x0d, 0x0a, 0x08, 0x0c, 0x09, 0x0b, 0x1b, 0x18,
    0x16, 0x1a, 0x17, 0x19, 0x1c, 0x26, 0x24, 0x28, 0x25, 0x27, 0x2b, 0x33, 0x35, 0x31, 0x32, 0x34,
    0x0f, 0x39, 0x29, 0x0e, 0x00, 0x01, 0x00, 0x00, 0x2a, 0x00, 0x38, 0x1d, 0x36, 0xb8, 0x9d, 0x00,
    0x00, 0x53, 0x00, 0x37, 0x00, 0x4e, 0x00, 0x00, 0x00, 0x00, 0x00, 0xb5, 0x9c, 0x00, 0x4a, 0x00,
    0x00, 0x00, 0x52, 0x4f, 0x50, 0x51, 0x4b, 0x4c, 0x4d, 0x47, 0x00, 0x48, 0x49, 0x00, 0x00, 0x00,
    0x3f, 0x40, 0x41, 0x3d, 0x42, 0x43, 0x00, 0x57, 0x00, 0x00, 0x00, 0x00, 0x00, 0x44, 0x00, 0x58,
    0x00, 0x00, 0xd2, 0xc7, 0xc9, 0xd3, 0x3e, 0xcf, 0x3c, 0xd1, 0x3b, 0xcb, 0xcd, 0xd0, 0xc8, 0x00,
];
