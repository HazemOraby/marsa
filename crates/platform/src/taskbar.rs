//! Gets the Windows taskbar out of the way and puts it back.
use crate::apps::TASKBAR;
use std::path::PathBuf;
use std::sync::Mutex;
use windows::Win32::Foundation::{HWND, LPARAM};
use windows::Win32::UI::Shell::*;
use windows::Win32::UI::WindowsAndMessaging::*;
use windows::core::w;

struct Changed {
    /// The user's own auto-hide setting.
    auto_hide: bool,
    /// Exists while the taskbar is changed, so a killed dock can still undo it next time.
    marker: PathBuf,
}

static CHANGED: Mutex<Option<Changed>> = Mutex::new(None);

fn bar() -> APPBARDATA {
    APPBARDATA {
        cbSize: size_of::<APPBARDATA>() as u32,
        hWnd: unsafe { FindWindowW(TASKBAR, None).unwrap_or_default() },
        ..Default::default()
    }
}

pub fn is_auto_hidden() -> bool {
    unsafe { SHAppBarMessage(ABM_GETSTATE, &mut bar()) as u32 & ABS_AUTOHIDE != 0 }
}

fn set_auto_hide(on: bool) {
    let mut data = bar();
    data.lParam = LPARAM(if on { ABS_AUTOHIDE } else { ABS_ALWAYSONTOP } as isize);
    unsafe {
        SHAppBarMessage(ABM_SETSTATE, &mut data);
    }
}

fn show(visible: bool) {
    let command = if visible { SW_SHOWNA } else { SW_HIDE };
    unsafe {
        let _ = ShowWindow(bar().hWnd, command);
        let mut other = HWND::default();
        while let Ok(next) = FindWindowExW(None, Some(other), w!("Shell_SecondaryTrayWnd"), None) {
            if next.is_invalid() {
                break;
            }
            let _ = ShowWindow(next, command);
            other = next;
        }
    }
}

pub fn is_visible() -> bool {
    unsafe { IsWindowVisible(bar().hWnd).as_bool() }
}

/// Explorer shows it again now and then, for example for a blinking app.
pub fn hide_again() {
    if is_visible() {
        show(false);
    }
}

/// Hides the taskbar, either until the mouse touches the screen edge or `fully`.
pub fn hide(marker: PathBuf, fully: bool) {
    let mut changed = CHANGED.lock().unwrap_or_else(|e| e.into_inner());
    if changed.is_none() {
        // A leftover marker holds the real setting; the current one is our own doing.
        let auto_hide = match std::fs::read_to_string(&marker) {
            Ok(text) => text.trim() == "auto-hide",
            Err(_) => is_auto_hidden(),
        };
        let _ = std::fs::write(&marker, if auto_hide { "auto-hide" } else { "visible" });
        *changed = Some(Changed { auto_hide, marker });
    }
    set_auto_hide(true);
    show(!fully);
}

/// Undoes `hide`. Safe to call at any time, also while crashing.
pub fn restore() {
    let Ok(mut changed) = CHANGED.try_lock() else { return };
    if let Some(c) = changed.take() {
        show(true);
        set_auto_hide(c.auto_hide);
        let _ = std::fs::remove_file(c.marker);
    }
}
