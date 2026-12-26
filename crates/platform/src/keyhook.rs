//! Takes over Alt+Tab, Win+Tab and Win+arrows. The hook runs on a thread of its own that does nothing else,
//! because every key press in the whole system waits for it.
use crate::event::{Notifier, SwitchKey};
use marsa_core::zones::Side;
use std::sync::atomic::{AtomicBool, AtomicIsize, AtomicU32, Ordering::*};
use std::sync::mpsc::channel;
use windows::Win32::Foundation::*;
use windows::Win32::System::SystemInformation::GetTickCount;
use windows::Win32::System::Threading::GetCurrentThreadId;
use windows::Win32::UI::Input::KeyboardAndMouse::*;
use windows::Win32::UI::WindowsAndMessaging::*;

/// Which keys the user wants us to take.
static ALT_TAB: AtomicBool = AtomicBool::new(false);
static WIN_TAB: AtomicBool = AtomicBool::new(false);
static ARROWS: AtomicBool = AtomicBool::new(false);
static TARGET: AtomicIsize = AtomicIsize::new(0);
/// Our switcher is on screen and Alt is still held.
static ACTIVE: AtomicBool = AtomicBool::new(false);
/// Leave Alt+Tab to Windows, for example in full-screen games.
static PAUSED: AtomicBool = AtomicBool::new(false);
/// Time of the oldest key the interface has not reacted to yet, 0 if none.
static WAITING_SINCE: AtomicU32 = AtomicU32::new(0);
/// If the interface hangs for this long, Windows gets its Alt+Tab back.
const PATIENCE_MS: u32 = 700;

pub struct KeyHook {
    thread: u32,
}

impl KeyHook {
    pub fn install(ui: Notifier) -> Option<Self> {
        TARGET.store(ui.0, Release);
        let (send, receive) = channel();
        std::thread::spawn(move || unsafe {
            let hook = SetWindowsHookExW(WH_KEYBOARD_LL, Some(on_key), Some(crate::window::instance()), 0);
            let _ = send.send(hook.is_ok().then(|| GetCurrentThreadId()));
            let Ok(hook) = hook else { return };
            let mut msg = MSG::default();
            while GetMessageW(&mut msg, None, 0, 0).as_bool() {}
            let _ = UnhookWindowsHookEx(hook);
        });
        Some(Self { thread: receive.recv().ok()?? })
    }
}

impl Drop for KeyHook {
    fn drop(&mut self) {
        unsafe {
            let _ = PostThreadMessageW(self.thread, WM_QUIT, WPARAM(0), LPARAM(0));
        }
    }
}

pub fn choose_keys(alt_tab: bool, win_tab: bool, arrows: bool) {
    ALT_TAB.store(alt_tab, Release);
    WIN_TAB.store(win_tab, Release);
    ARROWS.store(arrows, Release);
}

pub fn pause(paused: bool) {
    PAUSED.store(paused, Release);
}

/// The interface calls this whenever it handled a key.
pub fn acknowledge() {
    WAITING_SINCE.store(0, Release);
}

/// The interface closed the switcher itself, for example after a click.
pub fn finished() {
    ACTIVE.store(false, Release);
}

/// A key that no program uses. Pressing it while Alt is down keeps the active program
/// from opening its menu when Alt is released, and lets us bring a window forward.
pub fn press_nothing() {
    let key = |flags| INPUT {
        r#type: INPUT_KEYBOARD,
        Anonymous: INPUT_0 { ki: KEYBDINPUT { wVk: VIRTUAL_KEY(0xE8), dwFlags: flags, ..Default::default() } },
    };
    unsafe {
        SendInput(&[key(KEYBD_EVENT_FLAGS(0)), key(KEYEVENTF_KEYUP)], size_of::<INPUT>() as i32);
    }
}

fn tell(key: SwitchKey) {
    ui().switch(key);
}

/// The interface, which has to answer in time from now on.
fn ui() -> Notifier {
    let now = unsafe { GetTickCount() }.max(1);
    let _ = WAITING_SINCE.compare_exchange(0, now, AcqRel, Acquire);
    Notifier(TARGET.load(Acquire))
}

unsafe extern "system" fn on_key(code: i32, wp: WPARAM, lp: LPARAM) -> LRESULT {
    unsafe {
        let info = &*(lp.0 as *const KBDLLHOOKSTRUCT);
        // Keys sent by programs, our own included, are left alone.
        if code == HC_ACTION as i32 && info.flags.0 & LLKHF_INJECTED.0 == 0 && take(wp.0 as u32, info) {
            return LRESULT(1);
        }
        CallNextHookEx(None, code, wp, lp)
    }
}

/// Returns whether the key is ours and nobody else should see it.
fn take(message: u32, info: &KBDLLHOOKSTRUCT) -> bool {
    let down = message == WM_KEYDOWN || message == WM_SYSKEYDOWN;
    let held = |k: VIRTUAL_KEY| unsafe { GetAsyncKeyState(k.0 as i32) } < 0;
    let active = ACTIVE.load(Acquire);
    let since = WAITING_SINCE.load(Acquire);
    let hangs = since != 0 && info.time > since && info.time - since > PATIENCE_MS;
    let win = || (held(VK_LWIN) || held(VK_RWIN)) && !held(VK_CONTROL) && !held(VK_SHIFT) && !held(VK_MENU);
    match VIRTUAL_KEY(info.vkCode as u16) {
        VK_TAB if info.flags.0 & LLKHF_ALTDOWN.0 != 0 => {
            if !down {
                return active;
            }
            if hangs
                || (!active && (!ALT_TAB.load(Acquire) || PAUSED.load(Acquire) || held(VK_CONTROL) || held(VK_LWIN)))
            {
                return false;
            }
            if !active {
                press_nothing();
                ACTIVE.store(true, Release);
            }
            tell(if held(VK_SHIFT) { SwitchKey::Previous } else { SwitchKey::Next });
            true
        }
        VK_LMENU | VK_RMENU | VK_MENU if active && !down => {
            ACTIVE.store(false, Release);
            tell(SwitchKey::Choose);
            false
        }
        VK_ESCAPE if active => {
            if down {
                ACTIVE.store(false, Release);
                tell(SwitchKey::Cancel);
            }
            true
        }
        key @ (VK_LEFT | VK_UP | VK_RIGHT | VK_DOWN) if active => {
            if down {
                let back = key == VK_LEFT || key == VK_UP;
                tell(if back { SwitchKey::Previous } else { SwitchKey::Next });
            }
            true
        }
        key @ (VK_TAB | VK_LEFT | VK_RIGHT | VK_UP | VK_DOWN) if !active && !hangs && !PAUSED.load(Acquire) => {
            let wanted = if key == VK_TAB { &WIN_TAB } else { &ARROWS };
            if !wanted.load(Acquire) || !win() {
                return false;
            }
            if down {
                // Otherwise the Start menu would open once the Windows key goes up.
                press_nothing();
                match key {
                    VK_TAB => ui().overview(),
                    VK_LEFT => ui().snap(Side::Left),
                    VK_RIGHT => ui().snap(Side::Right),
                    VK_UP => ui().snap(Side::Up),
                    _ => ui().snap(Side::Down),
                }
            }
            true
        }
        _ => false,
    }
}
