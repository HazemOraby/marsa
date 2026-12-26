//! A small, safe drawing interface over Direct2D. All sizes are at 100% scaling.
use std::rc::Rc;
use windows::Win32::Graphics::Direct2D::Common::*;
use windows::Win32::Graphics::Direct2D::*;
use windows::Win32::Graphics::DirectWrite::*;
use windows::core::{Interface, PCWSTR, Result, w};
use windows_numerics::{Matrix3x2, Vector2};

#[derive(Clone, Copy, Debug, PartialEq)]
pub struct Area {
    pub x: f32,
    pub y: f32,
    pub w: f32,
    pub h: f32,
}

impl Area {
    pub const fn new(x: f32, y: f32, w: f32, h: f32) -> Self {
        Self { x, y, w, h }
    }

    pub fn contains(&self, (x, y): (f32, f32)) -> bool {
        x >= self.x && x < self.x + self.w && y >= self.y && y < self.y + self.h
    }

    pub fn center(&self) -> (f32, f32) {
        (self.x + self.w / 2.0, self.y + self.h / 2.0)
    }

    pub fn inset(&self, d: f32) -> Self {
        Self::new(self.x + d, self.y + d, self.w - 2.0 * d, self.h - 2.0 * d)
    }
}

/// Red, green, blue, opacity, each 0-1.
pub type Ink = [f32; 4];
pub const WHITE: Ink = [1.0, 1.0, 1.0, 1.0];

pub const fn white(opacity: f32) -> Ink {
    [1.0, 1.0, 1.0, opacity]
}

#[derive(Clone, Copy, PartialEq)]
pub enum Align {
    Left,
    Center,
    Right,
}

/// Symbols from Windows 11's own icon font.
pub mod glyph {
    pub const WIFI: char = '\u{E701}';
    pub const BLUETOOTH: char = '\u{E702}';
    pub const BRIGHTNESS: char = '\u{E706}';
    pub const SETTINGS: char = '\u{E713}';
    pub const VOLUME: char = '\u{E767}';
    pub const MUTE: char = '\u{E74F}';
    pub const PLAY: char = '\u{E768}';
    pub const PAUSE: char = '\u{E769}';
    pub const PREVIOUS: char = '\u{E892}';
    pub const NEXT: char = '\u{E893}';
    pub const SEARCH: char = '\u{E721}';
    pub const SNIP: char = '\u{E722}';
    pub const LOCK: char = '\u{E72E}';
    pub const CALCULATOR: char = '\u{E8EF}';
    pub const CLIPBOARD: char = '\u{E77F}';
    pub const GLOBE: char = '\u{E774}';
    pub const COMMAND: char = '\u{E756}';
    pub const APP: char = '\u{ECAA}';
    pub const CHARGING: char = '\u{E945}';
    pub const WIFI_1: char = '\u{E872}';
    pub const WIFI_2: char = '\u{E873}';
    pub const WIFI_3: char = '\u{E874}';
    pub const BACK: char = '\u{E76B}';
    pub const MORE: char = '\u{E76C}';
    pub const HEADPHONES: char = '\u{E7F6}';
    pub const MUSIC: char = '\u{E8D6}';
    pub const CLOSE: char = '\u{E8BB}';
    pub const POWER: char = '\u{E7E8}';
    pub const COLORS: char = '\u{E790}';
    pub const WINDOWS: char = '\u{E7C4}';
    pub const KEYBOARD: char = '\u{E765}';
    pub const DELETE: char = '\u{E74D}';
    pub const CHECK: char = '\u{E73E}';
    pub const MINIMIZED: char = '\u{E921}';
    pub const DOCUMENT: char = '\u{E8A5}';
    pub const FOLDER: char = '\u{E838}';
    pub const ADD: char = '\u{E710}';
    pub const PIN: char = '\u{E718}';
    pub const UNPIN: char = '\u{E77A}';
    pub const NO_NETWORK: char = '\u{F384}';
}

#[derive(Clone, Copy, PartialEq)]
pub enum Font {
    Text,
    /// All letters equally wide, like in a terminal.
    Mono,
    /// Handwriting.
    Script,
}

impl Font {
    fn name(self) -> PCWSTR {
        match self {
            Self::Text => TEXT_FONT,
            Self::Mono => w!("Cascadia Mono"),
            Self::Script => w!("Segoe Script"),
        }
    }
}

/// Fonts, created on first use and shared by everything that draws.
#[derive(Clone)]
pub struct Text(Rc<IDWriteFactory>);

impl Text {
    pub fn new() -> Result<Self> {
        Ok(Self(Rc::new(unsafe { DWriteCreateFactory(DWRITE_FACTORY_TYPE_SHARED)? })))
    }

    fn layout(&self, text: &str, size: f32, bold: bool, font: PCWSTR, width: f32) -> Result<IDWriteTextLayout> {
        unsafe {
            let weight = if bold { DWRITE_FONT_WEIGHT_SEMI_BOLD } else { DWRITE_FONT_WEIGHT_NORMAL };
            let (style, stretch) = (DWRITE_FONT_STYLE_NORMAL, DWRITE_FONT_STRETCH_NORMAL);
            let format = self.0.CreateTextFormat(font, None, weight, style, stretch, size, w!(""))?;
            format.SetWordWrapping(DWRITE_WORD_WRAPPING_NO_WRAP)?;
            // Long names end in "..." instead of being cut in half.
            let dots = self.0.CreateEllipsisTrimmingSign(&format)?;
            let trimming = DWRITE_TRIMMING { granularity: DWRITE_TRIMMING_GRANULARITY_CHARACTER, ..Default::default() };
            format.SetTrimming(&trimming, &dots)?;
            let utf16: Vec<u16> = text.encode_utf16().collect();
            self.0.CreateTextLayout(&utf16, &format, width.max(0.0), 1000.0)
        }
    }

    pub fn width(&self, text: &str, size: f32, bold: bool) -> f32 {
        self.width_in(Font::Text, text, size, bold)
    }

    fn width_in(&self, font: Font, text: &str, size: f32, bold: bool) -> f32 {
        let mut m = DWRITE_TEXT_METRICS::default();
        self.layout(text, size, bold, font.name(), 10_000.0)
            .and_then(|l| unsafe { l.GetMetrics(&mut m) })
            .map_or(0.0, |_| m.widthIncludingTrailingWhitespace)
    }
}

const TEXT_FONT: PCWSTR = w!("Segoe UI Variable Text");
const ICON_FONT: PCWSTR = w!("Segoe Fluent Icons");

pub struct Canvas<'a> {
    pub(crate) dc: &'a ID2D1DeviceContext,
    pub(crate) text: &'a Text,
}

impl<'a> Canvas<'a> {
    /// `at` is the corner of our picture in pixels, `scale` the display scaling.
    pub(crate) fn begin(dc: &'a ID2D1DeviceContext, text: &'a Text, at: (f32, f32), scale: f32) -> Self {
        unsafe {
            dc.SetDpi(96.0, 96.0);
            dc.SetTransform(&Matrix3x2 { m11: scale, m12: 0.0, m21: 0.0, m22: scale, m31: at.0, m32: at.1 });
            dc.Clear(Some(&D2D1_COLOR_F::default()));
            // ClearType needs an opaque background.
            dc.SetTextAntialiasMode(D2D1_TEXT_ANTIALIAS_MODE_GRAYSCALE);
        }
        Self { dc, text }
    }

    fn brush(&self, [r, g, b, a]: Ink) -> Option<ID2D1Brush> {
        let brush = unsafe { self.dc.CreateSolidColorBrush(&D2D1_COLOR_F { r, g, b, a }, None) };
        brush.ok()?.cast().ok()
    }

    fn rounded(a: Area, radius: f32) -> D2D1_ROUNDED_RECT {
        let r = radius.min(a.w / 2.0).min(a.h / 2.0);
        let rect = D2D_RECT_F { left: a.x, top: a.y, right: a.x + a.w, bottom: a.y + a.h };
        D2D1_ROUNDED_RECT { rect, radiusX: r, radiusY: r }
    }

    pub fn fill(&self, area: Area, radius: f32, ink: Ink) {
        if let Some(b) = self.brush(ink) {
            unsafe { self.dc.FillRoundedRectangle(&Self::rounded(area, radius), &b) };
        }
    }

    pub fn outline(&self, area: Area, radius: f32, width: f32, ink: Ink) {
        if let Some(b) = self.brush(ink) {
            unsafe { self.dc.DrawRoundedRectangle(&Self::rounded(area, radius), &b, width, None) };
        }
    }

    pub fn circle(&self, (x, y): (f32, f32), r: f32, ink: Ink) {
        self.fill(Area::new(x - r, y - r, 2.0 * r, 2.0 * r), r, ink);
    }

    /// Runs `draw` with everything outside `area` cut off.
    pub fn clipped(&self, area: Area, draw: impl FnOnce(&Self)) {
        let r = D2D_RECT_F { left: area.x, top: area.y, right: area.x + area.w, bottom: area.y + area.h };
        unsafe { self.dc.PushAxisAlignedClip(&r, D2D1_ANTIALIAS_MODE_ALIASED) };
        draw(self);
        unsafe { self.dc.PopAxisAlignedClip() };
    }

    #[allow(clippy::too_many_arguments)]
    fn write(&self, area: Area, text: &str, size: f32, bold: bool, align: Align, font: PCWSTR, ink: Ink) {
        let (Ok(layout), Some(brush)) = (self.text.layout(text, size, bold, font, area.w), self.brush(ink)) else {
            return;
        };
        unsafe {
            let _ = layout.SetTextAlignment(match align {
                Align::Left => DWRITE_TEXT_ALIGNMENT_LEADING,
                Align::Center => DWRITE_TEXT_ALIGNMENT_CENTER,
                Align::Right => DWRITE_TEXT_ALIGNMENT_TRAILING,
            });
            let mut m = DWRITE_TEXT_METRICS::default();
            if layout.GetMetrics(&mut m).is_ok() {
                let origin = Vector2 { x: area.x, y: area.y + (area.h - m.height) / 2.0 };
                self.dc.DrawTextLayout(origin, &layout, &brush, D2D1_DRAW_TEXT_OPTIONS_ENABLE_COLOR_FONT);
            }
        }
    }

    /// One line, centred vertically in `area`.
    pub fn text(&self, area: Area, text: &str, size: f32, bold: bool, align: Align, ink: Ink) {
        self.write(area, text, size, bold, align, TEXT_FONT, ink);
    }

    pub fn write_in(&self, font: Font, area: Area, text: &str, size: f32, align: Align, ink: Ink) {
        self.write(area, text, size, false, align, font.name(), ink);
    }

    pub fn width_in(&self, font: Font, text: &str, size: f32) -> f32 {
        self.text.width_in(font, text, size, false)
    }

    /// Part of a circle line, clockwise from the top. `part` is 0-1.
    pub fn arc(&self, (x, y): (f32, f32), r: f32, width: f32, part: f32, ink: Ink) {
        if part >= 0.999 {
            return self.outline(Area::new(x - r, y - r, 2.0 * r, 2.0 * r), r, width, ink);
        }
        if part <= 0.001 {
            return;
        }
        let Some(brush) = self.brush(ink) else { return };
        let angle = part * std::f32::consts::TAU;
        let draw = || -> Result<()> {
            unsafe {
                let factory = self.dc.GetFactory()?;
                let path = factory.CreatePathGeometry()?;
                let sink = path.Open()?;
                sink.BeginFigure(Vector2 { x, y: y - r }, D2D1_FIGURE_BEGIN_HOLLOW);
                // Short enough lines look round.
                let steps = (angle * r / 1.2).ceil().max(2.0);
                for i in 1..=steps as i32 {
                    let a = angle * i as f32 / steps;
                    sink.AddLine(Vector2 { x: x + r * a.sin(), y: y - r * a.cos() });
                }
                sink.EndFigure(D2D1_FIGURE_END_OPEN);
                sink.Close()?;
                self.dc.DrawGeometry(&path, &brush, width, None);
            }
            Ok(())
        };
        let _ = draw();
    }

    pub fn glyph(&self, (x, y): (f32, f32), glyph: char, size: f32, ink: Ink) {
        let area = Area::new(x - size, y - size, size * 2.0, size * 2.0);
        self.write(area, &glyph.to_string(), size, false, Align::Center, ICON_FONT, ink);
    }

    pub fn picture(&self, area: Area, w: u32, h: u32, bgra: &[u8]) {
        unsafe {
            if let Ok(bitmap) = crate::gpu::bitmap(self.dc, w, h, bgra) {
                let dest = D2D_RECT_F { left: area.x, top: area.y, right: area.x + area.w, bottom: area.y + area.h };
                let mode = D2D1_INTERPOLATION_MODE_HIGH_QUALITY_CUBIC;
                self.dc.DrawBitmap(&bitmap, Some(&dest), 1.0, mode, None, None);
            }
        }
    }

    pub fn text_width(&self, text: &str, size: f32, bold: bool) -> f32 {
        self.text.width(text, size, bold)
    }
}
