use crate::{hotkeys, log_error};
use anyhow::{bail, Result};
use std::{
    cell::RefCell,
    sync::{
        atomic::{AtomicBool, AtomicUsize, Ordering},
        mpsc,
    },
    thread,
};
use windows::Win32::{
    Foundation::*,
    System::{LibraryLoader::GetModuleHandleW, Threading::GetCurrentThreadId},
    UI::{Accessibility::*, Input::KeyboardAndMouse::*, WindowsAndMessaging::*},
};

pub const POINTER: u32 = WM_APP + 1;
pub const LEFT_CLICK: u32 = WM_APP + 2;
pub const RIGHT_CLICK: u32 = WM_APP + 3;
pub const KEY: u32 = WM_APP + 4;
pub const FOREGROUND: u32 = WM_APP + 5;
pub const SETTINGS: u32 = WM_APP + 6;
static TARGET: AtomicUsize = AtomicUsize::new(0);
static POINTER_PENDING: AtomicBool = AtomicBool::new(false);
pub static TRACK_POINTER: AtomicBool = AtomicBool::new(false);
thread_local! { static PRESSED: RefCell<[bool;256]> = const { RefCell::new([false;256]) }; }

fn post(message: u32, wparam: usize, lparam: isize) {
    let target = TARGET.load(Ordering::Relaxed);
    if target != 0 {
        unsafe {
            let _ = PostMessageW(
                Some(HWND(target as _)),
                message,
                WPARAM(wparam),
                LPARAM(lparam),
            );
        }
    }
}

unsafe extern "system" fn mouse(code: i32, wp: WPARAM, lp: LPARAM) -> LRESULT {
    if code >= 0 {
        match wp.0 as u32 {
            WM_MOUSEMOVE if TRACK_POINTER.load(Ordering::Relaxed) => {
                if !POINTER_PENDING.swap(true, Ordering::Relaxed) {
                    post(POINTER, 0, 0);
                }
            }
            WM_LBUTTONDOWN | WM_RBUTTONDOWN => {
                let data = &*(lp.0 as *const MSLLHOOKSTRUCT);
                post(
                    if wp.0 as u32 == WM_LBUTTONDOWN {
                        LEFT_CLICK
                    } else {
                        RIGHT_CLICK
                    },
                    data.pt.x as usize,
                    data.pt.y as isize,
                );
            }
            _ => (),
        }
    }
    CallNextHookEx(None, code, wp, lp)
}

unsafe extern "system" fn keyboard(code: i32, wp: WPARAM, lp: LPARAM) -> LRESULT {
    if code >= 0 {
        let data = &*(lp.0 as *const KBDLLHOOKSTRUCT);
        let vk = data.vkCode;
        let down = wp.0 as u32 == WM_KEYDOWN || wp.0 as u32 == WM_SYSKEYDOWN;
        if vk < 256 {
            PRESSED.with(|keys| {
                let mut keys = keys.borrow_mut();
                let repeat = down && keys[vk as usize];
                keys[vk as usize] = down;
                let modifier = matches!(vk, 0x10..=0x12 | 0x5B..=0x5C | 0xA0..=0xA5);
                if down && !modifier {
                    let mut mods = 0;
                    for (flag, group) in [
                        (hotkeys::CTRL, &[0x11usize, 0xA2, 0xA3][..]),
                        (hotkeys::SHIFT, &[0x10, 0xA0, 0xA1][..]),
                        (hotkeys::ALT, &[0x12, 0xA4, 0xA5][..]),
                        (hotkeys::WIN, &[0x5B, 0x5C][..]),
                    ] {
                        if group.iter().any(|i| keys[*i]) {
                            mods |= flag;
                        }
                    }
                    post(KEY, vk as usize | ((repeat as usize) << 16), mods as isize);
                }
            });
        }
    }
    CallNextHookEx(None, code, wp, lp)
}

unsafe extern "system" fn foreground(
    _: HWINEVENTHOOK,
    _: u32,
    _: HWND,
    _: i32,
    _: i32,
    _: u32,
    _: u32,
) {
    post(FOREGROUND, 0, 0);
}

pub fn acknowledge_pointer() {
    POINTER_PENDING.store(false, Ordering::Relaxed);
}

pub struct InputThread {
    id: u32,
    thread: Option<thread::JoinHandle<()>>,
    foreground: HWINEVENTHOOK,
}
impl InputThread {
    pub fn start(target: HWND) -> Result<Self> {
        TARGET.store(target.0 as usize, Ordering::Relaxed);
        let (tx, rx) = mpsc::channel();
        let thread = thread::spawn(move || unsafe {
            let mut msg = MSG::default();
            // Create the thread message queue before publishing its thread id.
            let _ = PeekMessageW(&mut msg, None, 0, 0, PM_NOREMOVE);
            PRESSED.with(|keys| {
                let mut keys = keys.borrow_mut();
                for i in 0..256 {
                    keys[i] = GetAsyncKeyState(i as i32) < 0;
                }
                // Low-level hooks report the left/right modifier keys. Avoid
                // retaining a stale generic modifier if it was held at startup.
                keys[0x10] = false;
                keys[0x11] = false;
                keys[0x12] = false;
            });
            let module = GetModuleHandleW(None).unwrap_or_default();
            let mouse_hook = SetWindowsHookExW(WH_MOUSE_LL, Some(mouse), Some(module.into()), 0);
            let key_hook =
                SetWindowsHookExW(WH_KEYBOARD_LL, Some(keyboard), Some(module.into()), 0);
            let ok = mouse_hook.is_ok() && key_hook.is_ok();
            let _ = tx.send((GetCurrentThreadId(), ok));
            if ok {
                while GetMessageW(&mut msg, None, 0, 0).0 > 0 {
                    let _ = TranslateMessage(&msg);
                    DispatchMessageW(&msg);
                }
            }
            if let Ok(hook) = mouse_hook {
                let _ = UnhookWindowsHookEx(hook);
            }
            if let Ok(hook) = key_hook {
                let _ = UnhookWindowsHookEx(hook);
            }
        });
        let (id, ok) = rx.recv()?;
        if !ok {
            let _ = thread.join();
            bail!("Windows input hooks could not be installed");
        }
        let foreground = unsafe {
            SetWinEventHook(
                EVENT_SYSTEM_FOREGROUND,
                EVENT_SYSTEM_FOREGROUND,
                None,
                Some(foreground),
                0,
                0,
                WINEVENT_OUTOFCONTEXT | WINEVENT_SKIPOWNPROCESS,
            )
        };
        Ok(Self {
            id,
            thread: Some(thread),
            foreground,
        })
    }
}
impl Drop for InputThread {
    fn drop(&mut self) {
        unsafe {
            TARGET.store(0, Ordering::Relaxed);
            let _ = UnhookWinEvent(self.foreground);
            if let Err(error) = PostThreadMessageW(self.id, WM_QUIT, WPARAM(0), LPARAM(0)) {
                log_error(&error.to_string());
            }
            if let Some(thread) = self.thread.take() {
                let _ = thread.join();
            }
        }
    }
}
