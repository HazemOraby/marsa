//! Icon extraction through the shell, the same source Explorer uses.
use crate::wide;
use windows::Win32::Foundation::SIZE;
use windows::Win32::Graphics::Gdi::*;
use windows::Win32::UI::Shell::*;
use windows::core::{Error, PCWSTR, Result};

/// Premultiplied BGRA, top row first.
pub struct IconPixels {
    pub width: u32,
    pub height: u32,
    pub bgra: Vec<u8>,
}

pub fn load(path: &str, size: i32) -> Result<IconPixels> {
    unsafe {
        let path = wide(path);
        let item: IShellItemImageFactory = SHCreateItemFromParsingName(PCWSTR(path.as_ptr()), None)?;
        let bitmap = item.GetImage(SIZE { cx: size, cy: size }, SIIGBF_ICONONLY)?;
        let result = read_pixels(bitmap);
        let _ = DeleteObject(bitmap.into());
        result
    }
}

/// The same without the empty margin, so all icons of a row look equally large.
pub fn load_trimmed(path: &str, size: i32) -> Result<IconPixels> {
    let icon = load(path, size)?;
    if icon.width != icon.height {
        return Ok(icon);
    }
    let (bgra, side) = marsa_core::icon::trim(&icon.bgra, icon.width as usize);
    Ok(IconPixels { width: side as u32, height: side as u32, bgra })
}

/// The same on a rounded square that looks alike for every app.
pub fn load_tile(path: &str, size: i32) -> Result<IconPixels> {
    let icon = load_trimmed(path, size)?;
    if icon.width != icon.height {
        return Ok(icon);
    }
    let side = marsa_core::icon::TILE as u32;
    let bgra = marsa_core::icon::tile(&icon.bgra, icon.width as usize);
    Ok(IconPixels { width: side, height: side, bgra })
}

unsafe fn read_pixels(bitmap: HBITMAP) -> Result<IconPixels> {
    unsafe {
        let mut info = BITMAP::default();
        GetObjectW(bitmap.into(), size_of::<BITMAP>() as i32, Some((&raw mut info).cast()));
        let (w, h) = (info.bmWidth, info.bmHeight.abs());
        if w <= 0 || h <= 0 {
            return Err(Error::from_thread());
        }
        let mut bgra = vec![0u8; (w * h * 4) as usize];
        let mut header = top_down_header(w, h);
        let dc = GetDC(None);
        let lines = GetDIBits(dc, bitmap, 0, h as u32, Some(bgra.as_mut_ptr().cast()), &mut header, DIB_RGB_COLORS);
        ReleaseDC(None, dc);
        if lines == 0 {
            return Err(Error::from_thread());
        }
        Ok(IconPixels { width: w as u32, height: h as u32, bgra })
    }
}

pub(crate) fn top_down_header(w: i32, h: i32) -> BITMAPINFO {
    BITMAPINFO {
        bmiHeader: BITMAPINFOHEADER {
            biSize: size_of::<BITMAPINFOHEADER>() as u32,
            biWidth: w,
            biHeight: -h,
            biPlanes: 1,
            biBitCount: 32,
            biCompression: BI_RGB.0 as _,
            ..Default::default()
        },
        ..Default::default()
    }
}
