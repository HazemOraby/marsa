//! Small system actions and facts.
use crate::wide;
use marsa_core::command::Command;
use windows::Win32::Foundation::*;
use windows::Win32::System::DataExchange::*;
use windows::Win32::System::Memory::*;
use windows::Win32::System::Ole::CF_UNICODETEXT;
use windows::Win32::System::Power::*;
use windows::Win32::System::Registry::*;
use windows::Win32::System::Shutdown::LockWorkStation;
use windows::Win32::System::SystemInformation::GetLocalTime;
use windows::Win32::UI::Input::KeyboardAndMouse::*;
use windows::Win32::UI::Shell::*;
use windows::Win32::UI::WindowsAndMessaging::*;
use windows::core::{PCWSTR, w};

/// Opens a program, document, web address or `ms-settings:` page.
pub fn open(target: &str, arguments: &str) {
    let (target, arguments) = (wide(target), wide(arguments));
    unsafe {
        ShellExecuteW(None, None, PCWSTR(target.as_ptr()), PCWSTR(arguments.as_ptr()), None, SW_SHOWNORMAL);
    }
}

/// Runs the commands that only concern Windows. Returns false for the others.
pub fn run(command: Command) -> bool {
    match command {
        Command::ToggleDark => set_dark(!is_dark()),
        Command::Screenshot => open("ms-screenclip:", ""),
        Command::WindowsSettings => open("ms-settings:", ""),
        Command::FocusSettings => open("ms-settings:notifications", ""),
        Command::ShowDesktop => press_win_d(),
        Command::Autostart => set_starts_with_windows(!starts_with_windows()),
        Command::Lock => unsafe {
            let _ = LockWorkStation();
        },
        Command::Sleep => unsafe {
            let _ = SetSuspendState(0, 0, 0);
        },
        Command::EmptyBin => unsafe {
            let _ = SHEmptyRecycleBinW(None, None, SHERB_NOCONFIRMATION);
        },
        Command::Restart => open("shutdown.exe", "/r /t 0"),
        Command::ShutDown => open("shutdown.exe", "/s /t 0"),
        _ => return false,
    }
    true
}

fn press_win_d() {
    let key = |vk, up| INPUT {
        r#type: INPUT_KEYBOARD,
        Anonymous: INPUT_0 {
            ki: KEYBDINPUT {
                wVk: vk,
                dwFlags: if up { KEYEVENTF_KEYUP } else { KEYBD_EVENT_FLAGS(0) },
                ..Default::default()
            },
        },
    };
    let d = VIRTUAL_KEY(b'D' as u16);
    let keys = [key(VK_LWIN, false), key(d, false), key(d, true), key(VK_LWIN, true)];
    unsafe {
        SendInput(&keys, size_of::<INPUT>() as i32);
    }
}

const PERSONALIZE: PCWSTR = w!(r"Software\Microsoft\Windows\CurrentVersion\Themes\Personalize");

pub fn is_dark() -> bool {
    crate::adaptive::read_dword(HKEY_CURRENT_USER, PERSONALIZE, w!("AppsUseLightTheme")) == Some(0)
}

pub fn set_dark(dark: bool) {
    let light = u32::from(!dark);
    unsafe {
        for name in [w!("AppsUseLightTheme"), w!("SystemUsesLightTheme")] {
            let data = Some((&raw const light).cast());
            let _ = RegSetKeyValueW(HKEY_CURRENT_USER, PERSONALIZE, name, REG_DWORD.0, data, 4);
        }
        // Tells running apps. The short limit keeps a hung app from blocking us.
        let area = w!("ImmersiveColorSet");
        SendMessageTimeoutW(
            HWND_BROADCAST,
            WM_SETTINGCHANGE,
            WPARAM(0),
            LPARAM(area.0 as isize),
            SMTO_ABORTIFHUNG | SMTO_NOTIMEOUTIFNOTHUNG,
            100,
            None,
        );
    }
}

const RUN: PCWSTR = w!(r"Software\Microsoft\Windows\CurrentVersion\Run");
const RUN_NAME: PCWSTR = w!("Marsa");

/// Until version 0.9 the program had another name.
pub fn adopt_old_autostart() {
    let old = w!("ShellDock");
    unsafe {
        if RegGetValueW(HKEY_CURRENT_USER, RUN, old, RRF_RT_REG_SZ, None, None, None).is_ok() {
            let _ = RegDeleteKeyValueW(HKEY_CURRENT_USER, RUN, old);
            set_starts_with_windows(true);
        }
    }
}

/// Does Windows start the shell when the user signs in?
pub fn starts_with_windows() -> bool {
    unsafe { RegGetValueW(HKEY_CURRENT_USER, RUN, RUN_NAME, RRF_RT_REG_SZ, None, None, None).is_ok() }
}

pub fn set_starts_with_windows(on: bool) {
    unsafe {
        if !on {
            let _ = RegDeleteKeyValueW(HKEY_CURRENT_USER, RUN, RUN_NAME);
        } else if let Ok(exe) = std::env::current_exe() {
            let text = wide(&format!("\"{}\"", exe.display()));
            let (data, bytes) = (Some(text.as_ptr().cast()), text.len() as u32 * 2);
            let _ = RegSetKeyValueW(HKEY_CURRENT_USER, RUN, RUN_NAME, REG_SZ.0, data, bytes);
        }
    }
}

/// Charge 0-100 and whether it is charging. `None` without a battery.
pub fn battery() -> Option<(u8, bool)> {
    let mut s = SYSTEM_POWER_STATUS::default();
    unsafe { GetSystemPowerStatus(&mut s).ok()? };
    // 128 = no battery, 255 = unknown.
    (s.BatteryFlag & 128 == 0 && s.BatteryLifePercent <= 100).then_some((s.BatteryLifePercent, s.ACLineStatus == 1))
}

/// Time and date the way the user set them up in Windows.
pub fn clock_text() -> (String, String) {
    use windows::Win32::Globalization::*;
    let text = |buffer: &[u16], len: i32| String::from_utf16_lossy(&buffer[..(len - 1).max(0) as usize]);
    let (mut time, mut date) = ([0u16; 64], [0u16; 64]);
    unsafe {
        let t = GetTimeFormatEx(None, TIME_NOSECONDS, None, None, Some(&mut time));
        let d = GetDateFormatEx(None, ENUM_DATE_FORMATS_FLAGS(0), None, w!("ddd d MMM"), Some(&mut date), None);
        (text(&time, t), text(&date, d))
    }
}

pub fn milliseconds_to_next_minute() -> u32 {
    let t = now();
    60_000 - (t.second as u32 * 1000 + t.millisecond as u32).min(59_999) + 20
}

pub struct Now {
    pub hour: u16,
    pub minute: u16,
    pub second: u16,
    pub millisecond: u16,
    /// 0 = Sunday.
    pub weekday: u16,
    pub day: u16,
    pub month: u16,
}

pub fn now() -> Now {
    let t = unsafe { GetLocalTime() };
    Now {
        hour: t.wHour,
        minute: t.wMinute,
        second: t.wSecond,
        millisecond: t.wMilliseconds,
        weekday: t.wDayOfWeek,
        day: t.wDay,
        month: t.wMonth,
    }
}

struct Clipboard;

impl Clipboard {
    fn open(owner: isize) -> Option<Self> {
        // Another program may hold it for a moment.
        for _ in 0..5 {
            if unsafe { OpenClipboard(Some(HWND(owner as _))) }.is_ok() {
                return Some(Self);
            }
            std::thread::sleep(std::time::Duration::from_millis(5));
        }
        None
    }
}

impl Drop for Clipboard {
    fn drop(&mut self) {
        unsafe {
            let _ = CloseClipboard();
        }
    }
}

/// Copied text, unless the program that copied it asked for privacy, as password
/// managers do.
pub fn clipboard_text(owner: isize) -> Option<String> {
    unsafe {
        let private = RegisterClipboardFormatW(w!("ExcludeClipboardContentFromMonitorProcessing"));
        let history = RegisterClipboardFormatW(w!("CanIncludeInClipboardHistory"));
        if IsClipboardFormatAvailable(private).is_ok() {
            return None;
        }
        let _open = Clipboard::open(owner)?;
        let read_u32 = |format: u32| -> Option<u32> {
            let h = HGLOBAL(GetClipboardData(format).ok()?.0);
            let p = GlobalLock(h) as *const u32;
            let value = (!p.is_null() && GlobalSize(h) >= 4).then(|| p.read_unaligned());
            let _ = GlobalUnlock(h);
            value
        };
        if IsClipboardFormatAvailable(history).is_ok() && read_u32(history) == Some(0) {
            return None;
        }
        let h = HGLOBAL(GetClipboardData(CF_UNICODETEXT.0 as u32).ok()?.0);
        let units = GlobalSize(h) / 2;
        // Nobody searches for a whole book.
        if units > 100_000 {
            return None;
        }
        let p = GlobalLock(h) as *const u16;
        if p.is_null() {
            return None;
        }
        let all = std::slice::from_raw_parts(p, units);
        let end = all.iter().position(|&c| c == 0).unwrap_or(units);
        let text = String::from_utf16_lossy(&all[..end]);
        let _ = GlobalUnlock(h);
        Some(text).filter(|t| !t.trim().is_empty())
    }
}

pub fn set_clipboard_text(owner: isize, text: &str) -> bool {
    unsafe {
        let data = wide(text);
        let Some(_open) = Clipboard::open(owner) else { return false };
        let Ok(h) = GlobalAlloc(GMEM_MOVEABLE, data.len() * 2) else { return false };
        let p = GlobalLock(h) as *mut u16;
        if p.is_null() {
            return false;
        }
        p.copy_from_nonoverlapping(data.as_ptr(), data.len());
        let _ = GlobalUnlock(h);
        let _ = EmptyClipboard();
        // Windows owns the memory from here on.
        SetClipboardData(CF_UNICODETEXT.0 as u32, Some(HANDLE(h.0))).is_ok()
    }
}
