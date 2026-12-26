//! Live window previews, drawn by Windows itself without copying any pixels.
use crate::popup::Popup;
use marsa_core::layout::Rect;
use windows::Win32::Foundation::*;
use windows::Win32::Graphics::Dwm::*;
use windows::Win32::UI::WindowsAndMessaging::*;
use windows::core::Result;

/// A see-through window that lies over a panel and holds the previews.
pub struct Thumbs {
    pub window: Popup,
    shown: Vec<isize>,
    /// The visible part of each window, if its picture has invisible borders too.
    parts: Vec<Option<RECT>>,
}

impl Thumbs {
    pub fn new(panel: &Popup) -> Result<Self> {
        Ok(Self { window: Popup::overlay(panel)?, shown: vec![], parts: vec![] })
    }

    /// Shows these windows. Areas are relative to `rect`, in pixels.
    pub fn show(&mut self, rect: Rect, windows: &[(isize, Rect)]) {
        self.clear();
        self.window.show(rect, false);
        for (window, area) in windows {
            // Windows without a picture keep their number.
            let id = unsafe { DwmRegisterThumbnail(self.window.hwnd, HWND(*window as _)).unwrap_or(0) };
            self.shown.push(id);
            self.fit(self.shown.len() - 1, *area);
        }
    }

    /// Shows a window as large as `area` allows, in its middle.
    fn fit(&self, i: usize, area: Rect) {
        let Some(id) = self.shown.get(i).copied().filter(|id| *id != 0) else { return };
        let mut fit = area;
        unsafe {
            if let Ok(size) = DwmQueryThumbnailSourceSize(id)
                && size.cx > 0
                && size.cy > 0
            {
                let k = (area.w as f32 / size.cx as f32).min(area.h as f32 / size.cy as f32);
                let (w, h) = ((size.cx as f32 * k) as i32, (size.cy as f32 * k) as i32);
                fit = Rect { x: area.x + (area.w - w) / 2, y: area.y + (area.h - h) / 2, w, h };
            }
            let place = DWM_THUMBNAIL_PROPERTIES {
                dwFlags: DWM_TNP_RECTDESTINATION | DWM_TNP_VISIBLE | DWM_TNP_OPACITY,
                rcDestination: RECT { left: fit.x, top: fit.y, right: fit.x + fit.w, bottom: fit.y + fit.h },
                opacity: 255,
                fVisible: true.into(),
                ..Default::default()
            };
            let _ = DwmUpdateThumbnailProperties(id, &place);
        }
    }

    /// Takes one window out and moves the others up into these areas, without any flicker.
    pub fn remove(&mut self, i: usize, areas: &[Rect]) {
        if i < self.shown.len() {
            let id = self.shown.remove(i);
            unsafe {
                let _ = DwmUnregisterThumbnail(id);
            }
        }
        areas.iter().enumerate().for_each(|(i, area)| self.fit(i, *area));
    }

    /// Prepares windows for moving, the first one in front. `place` follows for each.
    pub fn open(&mut self, rect: Rect, windows: &[isize]) {
        self.clear();
        self.window.show(rect, false);
        // Later ones lie on top. Windows without a picture keep their number.
        let mut shown: Vec<isize> = windows
            .iter()
            .rev()
            .map(|w| unsafe { DwmRegisterThumbnail(self.window.hwnd, HWND(*w as _)).unwrap_or(0) })
            .collect();
        shown.reverse();
        self.parts = windows.iter().zip(&shown).map(|(w, id)| visible_part(*w, *id)).collect();
        self.shown = shown;
    }

    /// Puts this window over all others.
    pub fn bring_forward(&mut self, i: usize, window: isize) {
        if let Some(id) = self.shown.get_mut(i) {
            unsafe {
                if let Ok(new) = DwmRegisterThumbnail(self.window.hwnd, HWND(window as _)) {
                    let _ = DwmUnregisterThumbnail(*id);
                    *id = new;
                }
            }
        }
    }

    pub fn place(&self, i: usize, r: Rect) {
        let part = self.parts.get(i).copied().flatten();
        let place = DWM_THUMBNAIL_PROPERTIES {
            dwFlags: DWM_TNP_RECTDESTINATION | DWM_TNP_VISIBLE | if part.is_some() { DWM_TNP_RECTSOURCE } else { 0 },
            rcSource: part.unwrap_or_default(),
            rcDestination: RECT { left: r.x, top: r.y, right: r.x + r.w, bottom: r.y + r.h },
            fVisible: true.into(),
            ..Default::default()
        };
        if let Some(id) = self.shown.get(i).filter(|id| **id != 0) {
            unsafe {
                let _ = DwmUpdateThumbnailProperties(*id, &place);
            }
        }
    }

    pub fn count(&self) -> usize {
        self.shown.iter().filter(|id| **id != 0).count()
    }

    pub fn clear(&mut self) {
        for id in self.shown.drain(..) {
            unsafe {
                let _ = DwmUnregisterThumbnail(id);
            }
        }
        if self.window.is_visible() {
            self.window.hide();
        }
    }
}

impl Drop for Thumbs {
    fn drop(&mut self) {
        self.clear();
    }
}

fn visible_part(window: isize, picture: isize) -> Option<RECT> {
    let mut outer = RECT::default();
    unsafe {
        let size = DwmQueryThumbnailSourceSize(picture).ok()?;
        GetWindowRect(HWND(window as _), &mut outer).ok()?;
        let frame = crate::tile::frame(window);
        let (x, y) = (frame.x - outer.left, frame.y - outer.top);
        let whole = size.cx == outer.right - outer.left && size.cy == outer.bottom - outer.top;
        (whole && (frame.w, frame.h) != (size.cx, size.cy) && x >= 0 && y >= 0).then_some(RECT {
            left: x,
            top: y,
            right: x + frame.w,
            bottom: y + frame.h,
        })
    }
}

pub fn title(window: isize) -> String {
    let mut text = [0u16; 200];
    let n = unsafe { GetWindowTextW(HWND(window as _), &mut text) };
    String::from_utf16_lossy(&text[..n.max(0) as usize])
}

/// Width divided by height, also for minimized windows.
pub fn aspect(window: isize) -> f32 {
    let hwnd = HWND(window as _);
    unsafe {
        let mut r = RECT::default();
        if IsIconic(hwnd).as_bool() {
            let mut p = WINDOWPLACEMENT { length: size_of::<WINDOWPLACEMENT>() as u32, ..Default::default() };
            let _ = GetWindowPlacement(hwnd, &mut p);
            r = p.rcNormalPosition;
        } else {
            let _ = GetWindowRect(hwnd, &mut r);
        }
        let (w, h) = (r.right - r.left, r.bottom - r.top);
        if w > 0 && h > 0 { w as f32 / h as f32 } else { 1.6 }
    }
}
