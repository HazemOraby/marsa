//! Replaces the normal mouse pointer until the shell quits. Nothing is written to the
//! user's settings, so Windows' own pointer is also back after signing out.
use marsa_core::cursor;
use marsa_core::style::Rgb;
use std::ffi::c_void;
use std::sync::atomic::{AtomicBool, AtomicU32, Ordering::*};
use windows::Win32::Graphics::Gdi::*;
use windows::Win32::System::Registry::HKEY_CURRENT_USER;
use windows::Win32::UI::HiDpi::GetSystemMetricsForDpi;
use windows::Win32::UI::WindowsAndMessaging::*;
use windows::core::{Result, w};

/// Where our pointer has its tip, 0 before the first one.
static TIP: AtomicU32 = AtomicU32::new(0);
static CHANGED: AtomicBool = AtomicBool::new(false);

/// Safe to call again, for example after Windows loaded its own pointers.
pub fn apply(dpi: u32, neon: Rgb) -> Result<()> {
    // Bigger if the user chose bigger pointers in Windows.
    let base = crate::adaptive::read_dword(HKEY_CURRENT_USER, w!(r"Control Panel\Cursors"), w!("CursorBaseSize"));
    let size = unsafe { GetSystemMetricsForDpi(SM_CXCURSOR, dpi) } * base.unwrap_or(32).clamp(32, 256) as i32 / 32;
    let size = size.clamp(32, 256);
    for (link, id) in [(false, OCR_NORMAL), (true, OCR_HAND)] {
        let (image, tip) = cursor::draw(size, link, neon);
        unsafe {
            let header = crate::icon::top_down_header(size, size);
            let mut bits: *mut c_void = std::ptr::null_mut();
            let color = CreateDIBSection(None, &header, DIB_RGB_COLORS, &mut bits, None, 0)?;
            bits.cast::<[u8; 4]>().copy_from_nonoverlapping(image.px.as_ptr(), image.px.len());
            let mask = CreateBitmap(size, size, 1, 1, None);
            let info = ICONINFO {
                fIcon: false.into(),
                xHotspot: tip as u32,
                yHotspot: tip as u32,
                hbmMask: mask,
                hbmColor: color,
            };
            let made = CreateIconIndirect(&info);
            let _ = DeleteObject(color.into());
            let _ = DeleteObject(mask.into());
            CHANGED.store(true, Release);
            TIP.store(tip as u32, Release);
            // Windows takes the pointer over and frees it.
            SetSystemCursor(HCURSOR(made?.0), id)?;
        }
    }
    Ok(())
}

/// False after Windows loaded its own pointers again. It does that without telling anyone,
/// for example after the lock screen or a question for administrator rights.
pub fn is_ours() -> bool {
    let mut info = ICONINFO::default();
    unsafe {
        let Ok(arrow) = LoadCursorW(None, IDC_ARROW) else { return true };
        if GetIconInfo(arrow.into(), &mut info).is_err() {
            return true;
        }
        let _ = DeleteObject(info.hbmColor.into());
        let _ = DeleteObject(info.hbmMask.into());
    }
    // The tip of the normal arrow is in its very corner.
    let tip = TIP.load(Acquire);
    info.xHotspot == tip && info.yHotspot == tip
}

/// Does what Windows does then, for the tests.
pub fn reset_like_windows() {
    unsafe {
        let _ = SystemParametersInfoW(SPI_SETCURSORS, 0, None, SYSTEM_PARAMETERS_INFO_UPDATE_FLAGS(0));
    }
}

pub fn is_changed() -> bool {
    CHANGED.load(Acquire)
}

/// Loads the user's own pointers again. Safe to call at any time, also while crashing.
pub fn restore() {
    if CHANGED.swap(false, AcqRel) {
        unsafe {
            let _ = SystemParametersInfoW(SPI_SETCURSORS, 0, None, SYSTEM_PARAMETERS_INFO_UPDATE_FLAGS(0));
        }
    }
}
