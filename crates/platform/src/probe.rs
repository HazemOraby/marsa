//! Measurements used only by the self-test.
use crate::wide;
use crate::window::instance;
use marsa_core::glass::Image;
use marsa_core::layout::Rect;
use windows::Win32::Foundation::*;
use windows::Win32::Graphics::Gdi::*;
use windows::Win32::UI::Shell::ShellExecuteW;
use windows::Win32::UI::WindowsAndMessaging::*;
use windows::core::{PCWSTR, Result, w};

/// Writes a picture that any viewer can open.
pub fn save_image(image: &Image, path: &std::path::Path) -> std::io::Result<()> {
    let (w, h) = (image.w as u32, image.h as u32);
    let mut file = b"BM".to_vec();
    for n in [54 + w * h * 4, 0, 54, 40, w, h.wrapping_neg(), 1 | 32 << 16, 0, 0, 0, 0, 0, 0] {
        file.extend(n.to_le_bytes());
    }
    file.extend(image.px.as_flattened());
    std::fs::write(path, file)
}

pub struct Capture(Image);

impl Capture {
    /// Copies part of the screen exactly as the user sees it.
    pub fn screen(rect: Rect) -> Result<Self> {
        crate::backdrop::screen(rect).map(Self)
    }

    pub fn save_bmp(&self, path: &std::path::Path) -> std::io::Result<()> {
        save_image(&self.0, path)
    }

    pub fn rgb(&self, x: i32, y: i32) -> [u8; 3] {
        let i = &self.0;
        let p = i.px[(y.clamp(0, i.h - 1) * i.w + x.clamp(0, i.w - 1)) as usize];
        [p[2], p[1], p[0]]
    }

    /// Brightness 0-255 at a position relative to the captured rectangle.
    pub fn luma(&self, x: i32, y: i32) -> f32 {
        let [r, g, b] = self.rgb(x, y);
        0.2126 * r as f32 + 0.7152 * g as f32 + 0.0722 * b as f32
    }
}

/// Records hard crashes, which Rust's panic hook never sees.
pub fn on_crash(report: fn(std::fmt::Arguments)) {
    use std::sync::OnceLock;
    use windows::Win32::System::Diagnostics::Debug::*;
    use windows::Win32::System::LibraryLoader::*;
    static REPORT: OnceLock<fn(std::fmt::Arguments)> = OnceLock::new();
    unsafe extern "system" fn filter(info: *const EXCEPTION_POINTERS) -> i32 {
        crate::restore();
        unsafe {
            let record = &*(*info).ExceptionRecord;
            let address = record.ExceptionAddress;
            let mut module = Default::default();
            let flags = GET_MODULE_HANDLE_EX_FLAG_FROM_ADDRESS | GET_MODULE_HANDLE_EX_FLAG_UNCHANGED_REFCOUNT;
            let _ = GetModuleHandleExW(flags, PCWSTR(address.cast()), &mut module);
            let mut name = [0u16; 260];
            let len = GetModuleFileNameW(Some(module), &mut name) as usize;
            if let Some(report) = REPORT.get() {
                report(format_args!(
                    "CRASH {:#x} in {} at +{:#x}, details {:x?}",
                    record.ExceptionCode.0,
                    String::from_utf16_lossy(&name[..len]),
                    address as usize - module.0 as usize,
                    &record.ExceptionInformation[..record.NumberParameters.min(4) as usize],
                ));
            }
        }
        0
    }
    let _ = REPORT.set(report);
    unsafe {
        SetUnhandledExceptionFilter(Some(filter));
    }
}

/// Process that would receive a click at this screen position.
pub fn click_owner(x: i32, y: i32) -> u32 {
    unsafe { owner(WindowFromPoint(POINT { x, y })) }
}

pub fn owner_of(window: isize) -> u32 {
    unsafe { owner(HWND(window as _)) }
}

pub fn move_window(window: isize, r: Rect) {
    unsafe {
        let _ = SetWindowPos(HWND(window as _), None, r.x, r.y, r.w, r.h, SWP_NOZORDER | SWP_NOACTIVATE);
    }
}

pub fn foreground_owner() -> u32 {
    unsafe { owner(GetForegroundWindow()) }
}

unsafe fn owner(hwnd: HWND) -> u32 {
    let mut pid = 0;
    unsafe { GetWindowThreadProcessId(hwnd, Some(&mut pid)) };
    pid
}

pub fn refresh_rate() -> i32 {
    unsafe {
        let dc = GetDC(None);
        let hz = GetDeviceCaps(Some(dc), VREFRESH);
        ReleaseDC(None, dc);
        // 0 and 1 mean "hardware default" rather than a real rate.
        if hz > 1 { hz } else { 60 }
    }
}

/// `.toml` usually has no program assigned, so always use Notepad.
pub fn edit_file(path: &str) {
    let path = wide(&format!("\"{path}\""));
    unsafe {
        ShellExecuteW(None, w!("open"), w!("notepad.exe"), PCWSTR(path.as_ptr()), None, SW_SHOWNORMAL);
    }
}

pub fn error_box(text: &str) {
    let text = wide(text);
    unsafe {
        MessageBoxW(None, PCWSTR(text.as_ptr()), w!("Marsa"), MB_OK | MB_ICONERROR);
    }
}

/// Half black, half white window shown behind the dock by a *separate process*, so that
/// focus loss and click-through are tested the way another app would experience them.
/// `as_app` gives it a normal app window instead, for testing the dock with.
pub fn run_test_card(rect: Rect, split_x: i32, as_app: bool) -> Result<()> {
    unsafe extern "system" fn proc(hwnd: HWND, msg: u32, wp: WPARAM, lp: LPARAM) -> LRESULT {
        unsafe {
            match msg {
                WM_PAINT => {
                    let mut ps = PAINTSTRUCT::default();
                    let dc = BeginPaint(hwnd, &mut ps);
                    let mut left = RECT::default();
                    let _ = GetClientRect(hwnd, &mut left);
                    let mut right = left;
                    left.right = GetWindowLongPtrW(hwnd, GWLP_USERDATA) as i32;
                    right.left = left.right;
                    FillRect(dc, &left, HBRUSH(GetStockObject(BLACK_BRUSH).0));
                    FillRect(dc, &right, HBRUSH(GetStockObject(WHITE_BRUSH).0));
                    let _ = EndPaint(hwnd, &ps);
                    LRESULT(0)
                }
                // Safety net if the dock dies before closing us.
                WM_TIMER | WM_CLOSE => {
                    PostQuitMessage(0);
                    LRESULT(0)
                }
                _ => DefWindowProcW(hwnd, msg, wp, lp),
            }
        }
    }
    unsafe {
        let class = WNDCLASSW {
            lpfnWndProc: Some(proc),
            hInstance: instance(),
            hCursor: LoadCursorW(None, IDC_ARROW)?,
            lpszClassName: w!("ShellTestCard"),
            ..Default::default()
        };
        RegisterClassW(&class);
        let hwnd = CreateWindowExW(
            if as_app { WS_EX_APPWINDOW } else { WS_EX_TOOLWINDOW },
            class.lpszClassName,
            w!("Shell test card"),
            if as_app { WS_POPUP | WS_THICKFRAME | WS_MINIMIZEBOX | WS_MAXIMIZEBOX } else { WS_POPUP },
            rect.x,
            rect.y,
            rect.w,
            rect.h,
            None,
            None,
            Some(class.hInstance),
            None,
        )?;
        SetWindowLongPtrW(hwnd, GWLP_USERDATA, split_x as _);
        let _ = ShowWindow(hwnd, SW_SHOW);
        let _ = SetForegroundWindow(hwnd);
        SetTimer(Some(hwnd), 1, 90_000, None);
        let mut msg = MSG::default();
        while GetMessageW(&mut msg, None, 0, 0).as_bool() {
            DispatchMessageW(&msg);
        }
    }
    Ok(())
}
