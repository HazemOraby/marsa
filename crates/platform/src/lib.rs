//! Safe wrappers around the Windows system APIs the shell uses.
#![cfg(windows)]
pub mod adaptive;
pub mod apps;
pub mod audio;
pub mod backdrop;
pub mod bluetooth;
pub mod brightness;
pub mod cursor;
pub mod drop;
pub mod event;
pub mod files;
pub mod hooks;
pub mod icon;
pub mod keyhook;
pub mod monitor;
pub mod notices;
pub mod popup;
pub mod probe;
pub mod recent;
pub mod stats;
pub mod system;
pub mod taskbar;
pub mod thumbs;
pub mod tile;
pub mod wifi;
pub mod window;
pub mod worker;
pub use windows::Win32::Foundation::HWND;
pub use windows::core::{Error, Result};

/// Puts everything back that the shell changed about Windows. Safe at any time.
pub fn restore() {
    taskbar::restore();
    cursor::restore();
}

pub fn wide(s: &str) -> Vec<u16> {
    s.encode_utf16().chain(Some(0)).collect()
}
