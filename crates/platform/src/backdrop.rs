//! Pictures of what lies behind our glass: the wallpaper for things that are always
//! there, the live screen for popups.
use crate::icon::top_down_header;
use marsa_core::glass::Image;
use marsa_core::layout::Rect;
use windows::Win32::Foundation::{COLORREF, GENERIC_READ};
use windows::Win32::Graphics::Gdi::*;
use windows::Win32::Graphics::Imaging::*;
use windows::Win32::System::Com::*;
use windows::Win32::UI::Shell::*;
use windows::core::{PCWSTR, Result};

/// Everything that decides how the wallpaper looks, to notice changes.
#[derive(Clone, Debug, Default, PartialEq)]
pub struct Wallpaper {
    path: Vec<u16>,
    changed: Option<std::time::SystemTime>,
    position: i32,
    background: u32,
}

impl Wallpaper {
    pub fn current() -> Self {
        unsafe {
            let Ok(desktop) = CoCreateInstance::<_, IDesktopWallpaper>(&DesktopWallpaper, None, CLSCTX_ALL) else {
                return Self::default();
            };
            let mut path = vec![];
            // The first monitor's picture if they differ.
            let first = desktop.GetMonitorDevicePathAt(0).ok();
            let id = first.map_or(PCWSTR::null(), |p| PCWSTR(p.0));
            if let Ok(p) = desktop.GetWallpaper(id) {
                path = p.as_wide().to_vec();
                path.push(0);
                CoTaskMemFree(Some(p.0.cast()));
            }
            if let Some(p) = first {
                CoTaskMemFree(Some(p.0.cast()));
            }
            let file = String::from_utf16_lossy(path.strip_suffix(&[0]).unwrap_or(&[]));
            Self {
                changed: std::fs::metadata(file).and_then(|m| m.modified()).ok(),
                path,
                position: desktop.GetPosition().map_or(DWPOS_FILL.0, |p| p.0),
                background: desktop.GetBackgroundColor().unwrap_or(COLORREF(0)).0,
            }
        }
    }

    /// Part of the wallpaper as it appears on a monitor of `screen` size.
    pub fn part(&self, screen: (i32, i32), part: Rect) -> Image {
        let [r, g, b, _] = self.background.to_le_bytes();
        let mut out = Image::new(part.w, part.h);
        out.px.fill([b, g, r, 255]);
        if self.path.len() > 1 {
            // On failure the plain background colour remains.
            let _ = unsafe { self.draw(screen, part, &mut out) };
        }
        out
    }

    unsafe fn draw(&self, screen: (i32, i32), part: Rect, out: &mut Image) -> Result<()> {
        unsafe {
            let wic: IWICImagingFactory = CoCreateInstance(&CLSID_WICImagingFactory, None, CLSCTX_INPROC_SERVER)?;
            let path = PCWSTR(self.path.as_ptr());
            let decoder = wic.CreateDecoderFromFilename(path, None, GENERIC_READ, WICDecodeMetadataCacheOnDemand)?;
            let frame = decoder.GetFrame(0)?;
            let (mut w, mut h) = (0, 0);
            frame.GetSize(&mut w, &mut h)?;
            let (sw, sh) = (screen.0 as f64, screen.1 as f64);
            let (kx, ky) = (sw / w as f64, sh / h as f64);
            let (kx, ky) = match DESKTOP_WALLPAPER_POSITION(self.position) {
                DWPOS_STRETCH => (kx, ky),
                DWPOS_FIT => (kx.min(ky), kx.min(ky)),
                DWPOS_CENTER | DWPOS_TILE => (1.0, 1.0),
                _ => (kx.max(ky), kx.max(ky)),
            };
            let (fw, fh) = ((w as f64 * kx).round().max(1.0), (h as f64 * ky).round().max(1.0));
            // Where the scaled picture starts on the screen.
            let (left, top) = (((sw - fw) / 2.0).round() as i32, ((sh - fh) / 2.0).round() as i32);
            let x0 = part.x.max(left).max(0);
            let y0 = part.y.max(top).max(0);
            let x1 = (part.x + part.w).min(left + fw as i32);
            let y1 = (part.y + part.h).min(top + fh as i32);
            if x1 <= x0 || y1 <= y0 {
                return Ok(());
            }
            let format = wic.CreateFormatConverter()?;
            format.Initialize(
                &frame,
                &GUID_WICPixelFormat32bppBGRA,
                WICBitmapDitherTypeNone,
                None,
                0.0,
                WICBitmapPaletteTypeCustom,
            )?;
            let scaler = wic.CreateBitmapScaler()?;
            scaler.Initialize(&format, fw as u32, fh as u32, WICBitmapInterpolationModeFant)?;
            let area = WICRect { X: x0 - left, Y: y0 - top, Width: x1 - x0, Height: y1 - y0 };
            let stride = area.Width * 4;
            let mut bytes = vec![0u8; (stride * area.Height) as usize];
            scaler.CopyPixels(&area, stride as u32, &mut bytes)?;
            for (row, line) in bytes.chunks_exact(stride as usize).enumerate() {
                let start = ((y0 - part.y + row as i32) * part.w + x0 - part.x) as usize;
                for (to, from) in out.px[start..].iter_mut().zip(line.as_chunks::<4>().0) {
                    *to = [from[0], from[1], from[2], 255];
                }
            }
            Ok(())
        }
    }
}

/// Copies part of the screen exactly as the user sees it.
pub fn screen(rect: Rect) -> Result<Image> {
    unsafe {
        let dc = GetDC(None);
        let mem = CreateCompatibleDC(Some(dc));
        let bmp = CreateCompatibleBitmap(dc, rect.w, rect.h);
        let old = SelectObject(mem, bmp.into());
        let copied = BitBlt(mem, 0, 0, rect.w, rect.h, Some(dc), rect.x, rect.y, SRCCOPY);
        SelectObject(mem, old);
        let mut image = Image::new(rect.w, rect.h);
        let mut header = top_down_header(rect.w, rect.h);
        let data = Some(image.px.as_mut_ptr().cast());
        let lines = GetDIBits(mem, bmp, 0, rect.h as u32, data, &mut header, DIB_RGB_COLORS);
        let _ = DeleteObject(bmp.into());
        let _ = DeleteDC(mem);
        ReleaseDC(None, dc);
        copied?;
        if lines == 0 { Err(windows::core::Error::from_thread()) } else { Ok(image) }
    }
}
