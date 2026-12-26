//! What Control Center and search have in common: glass over a frozen picture of the
//! screen, a fade in and out, and closing when the user turns elsewhere.
use anyhow::{Context, Result};
use marsa_core::glass::{self, Glass, Image, Shape};
use marsa_core::layout::Rect;
use marsa_core::style::{Rgb, Style};
use marsa_platform::popup::Popup;
use marsa_platform::{backdrop, event};
use marsa_ui::canvas::{Area, Canvas, Ink, WHITE, white};
use marsa_ui::{Compositor, Gpu, PanelScene};
use std::time::Duration;

pub const TIMER_HIDE: usize = 100;
const FADE_IN: Duration = Duration::from_millis(200);
const FADE_OUT: Duration = Duration::from_millis(130);

/// The user's own colour, and what can be read on it.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct Accent {
    pub fill: Ink,
    pub text: Ink,
}

impl Accent {
    pub fn new(Rgb(r, g, b): Rgb) -> Self {
        let [r, g, b] = [r, g, b].map(|c| c as f32 / 255.0);
        let bright = 0.3 * r + 0.59 * g + 0.11 * b > 0.62;
        Self { fill: [r, g, b, 1.0], text: if bright { [0.04, 0.05, 0.07, 1.0] } else { WHITE } }
    }
}

/// How things look right now.
#[derive(Clone, Copy)]
pub struct Look {
    pub style: Style,
    pub scale: f32,
    pub animate: bool,
    /// False for high contrast or when the user turned transparency off.
    pub glass: bool,
    pub accent: Accent,
}

pub struct Popover {
    pub window: Popup,
    scene: PanelScene,
    rect: Rect,
    behind: Image,
    pub look: Look,
    closing: bool,
    /// Takes the keyboard while open.
    focus: bool,
    /// Large panels work with a picture this many times smaller. Their glass is soft, so
    /// nobody sees it, and it takes a tenth of the time.
    coarse: i32,
    /// Rounded outline of a coarse panel, drawn sharply on top.
    rim: Option<(Area, f32)>,
    /// Point the panel grows out of, in pixels.
    origin: (f32, f32),
}

impl Popover {
    pub fn new(compositor: &Compositor, look: Look, focus: bool, coarse: i32) -> Result<Self> {
        let window = Popup::create(focus).context("creating a panel window")?;
        let scene = PanelScene::new(compositor, window.hwnd).context("creating a panel")?;
        let rect = Rect::default();
        Ok(Self {
            window,
            scene,
            rect,
            behind: Image::default(),
            look,
            closing: false,
            focus,
            coarse,
            rim: None,
            origin: (0.0, 0.0),
        })
    }

    pub fn rect(&self) -> Rect {
        self.rect
    }

    pub fn is_open(&self) -> bool {
        self.window.is_visible() && !self.closing
    }

    /// Takes the picture behind the panel. `softness` is a blur at 100% scaling.
    pub fn prepare(&mut self, rect: Rect, origin: (f32, f32), look: Look, softness: f32) -> Result<()> {
        if self.window.is_visible() {
            // Still fading out from last time; it must not end up in the picture.
            self.window.hide();
            event::wait_for_frame();
            event::wait_for_frame();
        }
        (self.rect, self.origin, self.look, self.closing) = (rect, origin, look, false);
        self.behind = backdrop::screen(rect).context("reading the screen")?.shrink(self.coarse);
        self.behind.blur(softness * look.scale / self.coarse as f32);
        Ok(())
    }

    /// Draws glass behind these areas. `opacity` keeps text readable on busy pictures.
    pub fn set_glass(&mut self, gpu: &Gpu, areas: &[(Area, f32)], opacity: f32) -> Result<()> {
        let k = self.look.scale;
        if self.coarse > 1 {
            return self.set_coarse_glass(gpu, areas, opacity);
        }
        self.rim = None;
        let px = |v: f32| (v * k).round() as i32;
        let shapes: Vec<Shape> = areas
            .iter()
            .map(|(a, radius)| Shape {
                rect: Rect { x: px(a.x), y: px(a.y), w: px(a.x + a.w) - px(a.x), h: px(a.y + a.h) - px(a.y) },
                radius: radius * k,
            })
            .collect();
        let s = &self.look.style;
        let glass = Glass {
            tint: s.tint,
            tint_opacity: if self.look.glass { s.tint_opacity.max(opacity) } else { 1.0 },
            saturation: s.saturation,
            bezel: 18.0 * k,
            refraction: 1.0,
            shine: if self.look.glass { 0.35 + 0.55 * s.shine } else { 0.15 },
            rim: 1.4 * k,
        };
        let image = glass::render(&self.behind, (0, 0), self.rect.w, self.rect.h, &shapes, &glass);
        self.scene.set_glass(gpu, Some(&image), None)?;
        Ok(())
    }

    /// One large pane. Windows stretches it and cuts the round corners.
    fn set_coarse_glass(&mut self, gpu: &Gpu, areas: &[(Area, f32)], opacity: f32) -> Result<()> {
        let Some(&(area, radius)) = areas.first() else { return Ok(()) };
        let k = self.look.scale;
        let small = k / self.coarse as f32;
        let s = &self.look.style;
        let glass = Glass {
            tint: s.tint,
            tint_opacity: if self.look.glass { s.tint_opacity.max(opacity) } else { 1.0 },
            saturation: s.saturation,
            bezel: 18.0 * small,
            refraction: 1.0,
            shine: 0.0,
            rim: 1.0,
        };
        let (w, h) = ((area.w * small).ceil() as i32, (area.h * small).ceil() as i32);
        let rect = Rect { x: 0, y: 0, w, h };
        // The square one fills the corners, which are cut at full sharpness later.
        let shapes = [Shape { rect, radius: 0.0 }, Shape { rect, radius: radius * small }];
        let image = glass::render(&self.behind, (0, 0), w, h, &shapes, &glass);
        self.scene.set_glass(gpu, Some(&image), Some((area.w * k, area.h * k, radius * k)))?;
        self.rim = Some((area, radius));
        Ok(())
    }

    pub fn paint(&mut self, gpu: &Gpu, paint: impl FnOnce(&Canvas)) -> Result<()> {
        let (rim, shine) = (self.rim, if self.look.glass { 0.2 + 0.25 * self.look.style.shine } else { 0.15 });
        self.scene.paint(gpu, (self.rect.w, self.rect.h), self.look.scale, |c| {
            paint(c);
            if let Some((area, radius)) = rim {
                c.outline(area.inset(0.5), radius - 0.5, 1.0, white(shine));
            }
        })?;
        Ok(())
    }

    pub fn show(&mut self) -> Result<()> {
        // Transparent first, so nothing flashes before the animation starts.
        self.scene.animate(true, self.origin, if self.look.animate { FADE_IN } else { Duration::ZERO })?;
        self.window.show(self.rect, self.focus);
        Ok(())
    }

    pub fn close(&mut self) -> Result<()> {
        if !self.is_open() {
            return Ok(());
        }
        self.window.capture_mouse(false);
        if self.look.animate {
            self.closing = true;
            self.scene.animate(false, self.origin, FADE_OUT)?;
            self.window.set_timer(TIMER_HIDE, FADE_OUT.as_millis() as u32);
        } else {
            self.finish_closing()?;
        }
        Ok(())
    }

    /// When the fade is over. A panel that was opened again meanwhile stays.
    pub fn finish_closing(&mut self) -> Result<()> {
        if self.closing || !self.look.animate {
            self.closing = false;
            self.window.hide();
            self.behind = Image::default();
            self.scene.clear()?;
        }
        Ok(())
    }

    /// Pixels to sizes at 100% scaling.
    pub fn point(&self, x: i32, y: i32) -> (f32, f32) {
        (x as f32 / self.look.scale, y as f32 / self.look.scale)
    }
}
