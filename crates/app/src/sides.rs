//! What lies on the desktop left and right of the dock: how busy the computer is, and the
//! user's signature.
use crate::popover::Look;
use anyhow::{Context, Result};
use marsa_core::layout::Rect;
use marsa_core::style::Rgb;
use marsa_platform::event::Event;
use marsa_platform::popup::Popup;
use marsa_platform::stats::{self, Meter, Reading};
use marsa_ui::canvas::{Align, Area, Canvas, Font, Ink};
use marsa_ui::{Compositor, Gpu, PanelScene};
use std::time::Duration;

pub const STATS_WIDTH: f32 = 196.0;
pub const SIGNATURE_WIDTH: f32 = 210.0;
/// Distance to the edge of the screen, and at least to the dock.
const EDGE: f32 = 22.0;

#[derive(Clone, Copy, Debug, PartialEq)]
pub struct Colors {
    pub accent: Rgb,
    /// For bright wallpapers.
    pub dark_text: bool,
}

impl Colors {
    fn ink(&self, a: f32) -> Ink {
        if self.dark_text { [0.05, 0.06, 0.08, a] } else { [1.0, 1.0, 1.0, a] }
    }

    fn accent(&self, a: f32) -> Ink {
        let Rgb(r, g, b) = self.accent;
        [r as f32 / 255.0, g as f32 / 255.0, b as f32 / 255.0, a]
    }
}

/// "3.4 MB", short enough for its column.
fn amount(bytes: u64) -> String {
    match bytes as f64 / 1024.0 {
        k if k < 1.0 => "0 KB".into(),
        k if k < 1000.0 => format!("{k:.0} KB"),
        k if k < 10_240.0 => format!("{:.1} MB", k / 1024.0),
        k => format!("{:.0} MB", k / 1024.0),
    }
}

/// What can be seen of a reading.
type Shown = (u8, u8, String, String);

fn shown(r: &Reading) -> Shown {
    (r.cpu, r.ram, amount(r.down), amount(r.up))
}

pub fn paint_stats(c: &Canvas, h: f32, r: &Reading, colors: Colors) {
    let ring = |x: f32, name: &str, percent: u8| {
        let middle = (x + 21.0, h / 2.0 - 6.0);
        c.arc(middle, 18.0, 3.2, 1.0, colors.ink(0.15));
        // A wide faint line under a thin bright one looks like neon.
        c.arc(middle, 18.0, 7.0, percent as f32 / 100.0, colors.accent(0.22));
        c.arc(middle, 18.0, 3.2, percent as f32 / 100.0, colors.accent(1.0));
        let number = Area::new(middle.0 - 20.0, middle.1 - 10.0, 40.0, 20.0);
        c.text(number, &percent.to_string(), 12.0, true, Align::Center, colors.ink(0.95));
        let label = Area::new(middle.0 - 24.0, middle.1 + 20.0, 48.0, 14.0);
        c.write_in(Font::Mono, label, name, 9.5, Align::Center, colors.ink(0.6));
    };
    ring(0.0, "CPU", r.cpu);
    ring(54.0, "RAM", r.ram);
    for (y, sign, bytes) in [(h / 2.0 - 18.0, "\u{2193}", r.down), (h / 2.0 + 1.0, "\u{2191}", r.up)] {
        c.write_in(Font::Mono, Area::new(112.0, y, 14.0, 17.0), sign, 12.0, Align::Left, colors.accent(1.0));
        let text = format!("{}/s", amount(bytes));
        c.write_in(Font::Mono, Area::new(126.0, y, 70.0, 17.0), &text, 10.5, Align::Left, colors.ink(0.85));
    }
}

pub fn paint_signature(c: &Canvas, h: f32, name: &str, uptime: &str, colors: Colors) {
    let area = Area::new(0.0, h / 2.0 - 28.0, SIGNATURE_WIDTH, 36.0);
    c.write_in(Font::Script, area, name, 23.0, Align::Right, colors.ink(0.96));
    // A terminal knows only plain letters.
    let plain = name.split_whitespace().next().filter(|n| n.chars().all(|c| c.is_ascii_alphanumeric()));
    let user = plain.map_or_else(stats::user_name, str::to_string).to_lowercase();
    let prompt = format!("root@{user}:~# ");
    let rest = format!("up {uptime}");
    let line = |w: f32| Area::new(SIGNATURE_WIDTH - w, h / 2.0 + 9.0, w, 16.0);
    let wide = |t: &str| c.width_in(Font::Mono, t, 10.5).ceil() + 1.0;
    c.write_in(Font::Mono, line(wide(&rest)), &rest, 10.5, Align::Right, colors.ink(0.7));
    let start = wide(&rest);
    let mut before = line(start + wide(&prompt));
    before.w -= start;
    c.write_in(Font::Mono, before, &prompt, 10.5, Align::Left, colors.accent(1.0));
}

fn uptime() -> String {
    let minutes = stats::uptime() / 60;
    match (minutes / 1440, minutes / 60 % 24, minutes % 60) {
        (0, 0, m) => format!("{m}m"),
        (0, h, m) => format!("{h}h {m}m"),
        (d, h, _) => format!("{d}d {h}h"),
    }
}

/// `text` from the settings: "auto" is the user's own name.
pub fn signature(text: &str) -> String {
    if text != "auto" {
        return text.trim().chars().take(24).collect();
    }
    let name = stats::user_name();
    let mut letters = name.chars();
    letters.next().map_or(String::new(), |c| c.to_uppercase().chain(letters).collect())
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Clicked {
    Numbers,
    Signature,
}

struct Side {
    window: Popup,
    scene: PanelScene,
    rect: Rect,
    raised: bool,
}

impl Side {
    fn new(compositor: &Compositor) -> Result<Self> {
        let window = Popup::on_desktop().context("creating a window beside the dock")?;
        let scene = PanelScene::new(compositor, window.hwnd)?;
        scene.animate(true, (0.0, 0.0), Duration::ZERO)?;
        Ok(Self { window, scene, rect: Rect::default(), raised: false })
    }

    /// `None` hides it. Returns whether it has to be drawn.
    fn place(&mut self, rect: Option<Rect>, raised: bool) -> bool {
        let Some(rect) = rect else {
            if self.window.is_visible() {
                self.window.hide();
            }
            return false;
        };
        let fresh = !self.window.is_visible() || rect != self.rect;
        if fresh || raised != self.raised {
            (self.rect, self.raised) = (rect, raised);
            self.window.lay(rect, raised);
        }
        fresh
    }
}

/// Where the dock is and what is wanted.
#[derive(Clone, Debug, PartialEq)]
pub struct Place {
    pub screen: Rect,
    /// The bar at rest, on the screen.
    pub bar: Rect,
    pub stats: bool,
    /// Empty for none.
    pub signature: String,
    pub colors: Colors,
    /// The desktop itself is in front.
    pub raised: bool,
    /// Nothing at all, for example during a game.
    pub hidden: bool,
}

pub struct Sides {
    left: Side,
    right: Side,
    meter: Meter,
    pub reading: Reading,
    scale: f32,
    place: Option<Place>,
    painted: Option<(Shown, String)>,
}

impl Sides {
    pub fn new(compositor: &Compositor) -> Result<Self> {
        let mut meter = Meter::default();
        // The first reading only gives the others something to compare with.
        meter.read();
        Ok(Self {
            left: Side::new(compositor)?,
            right: Side::new(compositor)?,
            meter,
            reading: Reading::default(),
            scale: 1.0,
            place: None,
            painted: None,
        })
    }

    pub fn place(&mut self, gpu: &Gpu, look: Look, place: Place) -> Result<()> {
        if self.place.as_ref() == Some(&place) && self.scale == look.scale {
            return Ok(());
        }
        let k = look.scale;
        let (s, bar) = (place.screen, place.bar);
        let (left_room, right_room) = (bar.x - s.x, s.x + s.w - bar.x - bar.w);
        let fit = |width: f32, room: i32| {
            (((width + 2.0 * EDGE) * k) as i32 <= room && !place.hidden).then_some((width * k) as i32)
        };
        let edge = (EDGE * k) as i32;
        let left = fit(STATS_WIDTH, left_room).filter(|_| place.stats);
        let right = fit(SIGNATURE_WIDTH, right_room).filter(|_| !place.signature.is_empty());
        self.left.place(left.map(|w| Rect { x: s.x + edge, w, ..bar }), place.raised);
        self.right.place(right.map(|w| Rect { x: s.x + s.w - edge - w, w, ..bar }), place.raised);
        self.scale = k;
        self.place = Some(place);
        self.painted = None;
        self.repaint(gpu)
    }

    pub fn is_for(&self, window: isize) -> bool {
        self.left.window.id() == window || self.right.window.id() == window
    }

    pub fn shown(&self) -> (bool, bool) {
        (self.left.window.is_visible(), self.right.window.is_visible())
    }

    pub fn areas(&self) -> (Rect, Rect) {
        (self.left.rect, self.right.rect)
    }

    /// Measures again. Draws only what changed.
    pub fn tick(&mut self, gpu: &Gpu) -> Result<()> {
        if self.left.window.is_visible() {
            self.reading = self.meter.read();
        }
        self.repaint(gpu)
    }

    /// Draws everything again, to measure what that costs.
    pub fn redraw(&mut self, gpu: &Gpu) -> Result<()> {
        self.painted = None;
        self.repaint(gpu)
    }

    fn repaint(&mut self, gpu: &Gpu) -> Result<()> {
        let Some(place) = &self.place else { return Ok(()) };
        let (reading, time, colors) = (self.reading, uptime(), place.colors);
        let k = self.scale;
        if self.left.window.is_visible() && self.painted.as_ref().is_none_or(|p| p.0 != shown(&reading)) {
            let r = self.left.rect;
            self.left.scene.paint(gpu, (r.w, r.h), k, |c| paint_stats(c, r.h as f32 / k, &reading, colors))?;
        }
        if self.right.window.is_visible() && self.painted.as_ref().is_none_or(|p| p.1 != time) {
            let r = self.right.rect;
            let name = &place.signature;
            self.right.scene.paint(gpu, (r.w, r.h), k, |c| paint_signature(c, r.h as f32 / k, name, &time, colors))?;
        }
        self.painted = Some((shown(&reading), time));
        Ok(())
    }

    pub fn handle(&self, window: isize, e: Event) -> Option<Clicked> {
        let numbers = window == self.left.window.id();
        matches!(e, Event::Click { .. }).then_some(if numbers { Clicked::Numbers } else { Clicked::Signature })
    }
}
