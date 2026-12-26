//! The slim bar at the top: active app on the left, status and clock on the right.
use crate::popover::Look;
use anyhow::{Context, Result};
use marsa_core::command::Command;
use marsa_core::layout::Rect;
use marsa_platform::event::Event;
use marsa_platform::popup::{Popup, Reserved};
use marsa_platform::system;
use marsa_ui::canvas::{Align, Area, Canvas, Ink, glyph};
use marsa_ui::{Compositor, Gpu, PanelScene};
use std::time::Duration;

pub const HEIGHT: f32 = 30.0;
const TIMER_CLOCK: usize = 1;

#[derive(Clone, Debug, Default, PartialEq)]
pub struct State {
    pub app: String,
    pub time: String,
    pub date: String,
    pub battery: Option<(u8, bool)>,
    pub online: bool,
    /// White text on dark wallpapers, black on bright ones.
    pub dark_text: bool,
    pub hovered: Option<Command>,
}

/// Draws the bar and returns where its buttons are.
pub fn paint(c: &Canvas, width: f32, s: &State) -> Vec<(Area, Command)> {
    let ink = |a: f32| -> Ink { if s.dark_text { [0.05, 0.06, 0.08, a] } else { [1.0, 1.0, 1.0, a] } };
    let all = |x: f32, w: f32| Area::new(x, 0.0, w, HEIGHT);
    c.text(all(18.0, width / 3.0), &s.app, 13.0, true, Align::Left, ink(1.0));

    let mut zones = vec![];
    let clock = format!("{}   {}", s.date, s.time);
    let clock_width = c.text_width(&clock, 13.0, true) + 4.0;
    c.text(all(width - 18.0 - clock_width, clock_width), &clock, 13.0, true, Align::Right, ink(1.0));
    let mut right = width - 24.0 - clock_width;
    let mut place = |w: f32, command: Command| {
        right -= w;
        let area = Area::new(right, 3.0, w, HEIGHT - 6.0);
        zones.push((area, command));
        if s.hovered == Some(command) {
            c.fill(area, 8.0, ink(0.14));
        }
        area
    };
    c.glyph(place(34.0, Command::Settings).center(), glyph::SETTINGS, 14.0, ink(1.0));
    // Two sliders, the usual sign for quick settings.
    let (x, y) = place(36.0, Command::ControlCenter).center();
    for (dy, knob) in [(-4.0, 3.5), (4.0, -3.5)] {
        c.fill(Area::new(x - 8.0, y + dy - 0.8, 16.0, 1.6), 0.8, ink(0.9));
        c.circle((x + knob, y + dy), 3.0, ink(1.0));
    }
    c.glyph(place(34.0, Command::Search).center(), glyph::SEARCH, 14.0, ink(1.0));
    let net = if s.online { glyph::WIFI } else { glyph::NO_NETWORK };
    let (x, y) = { (right - 17.0, HEIGHT / 2.0) };
    c.glyph((x, y), net, 15.0, ink(if s.online { 1.0 } else { 0.6 }));
    right -= 34.0;
    if let Some((percent, charging)) = s.battery {
        battery(c, right - 32.0, percent, charging, &ink);
        let text = format!("{percent}%");
        c.text(all(right - 84.0, 46.0), &text, 12.0, false, Align::Right, ink(1.0));
    }
    zones
}

fn battery(c: &Canvas, x: f32, percent: u8, charging: bool, ink: &dyn Fn(f32) -> Ink) {
    let y = HEIGHT / 2.0;
    let body = Area::new(x, y - 6.0, 24.0, 12.0);
    c.outline(body, 3.5, 1.1, ink(0.65));
    c.fill(Area::new(x + 25.5, y - 2.0, 1.8, 4.0), 0.9, ink(0.65));
    let level = match (charging, percent) {
        (true, _) => [0.2, 0.82, 0.36, 1.0],
        (_, 0..=20) => [1.0, 0.27, 0.23, 1.0],
        _ => ink(1.0),
    };
    c.fill(Area::new(x + 2.0, y - 4.0, 20.0 * percent as f32 / 100.0, 8.0), 2.0, level);
    if charging {
        c.glyph((x + 12.0, y), glyph::CHARGING, 10.0, ink(1.0));
    }
}

pub struct TopBar {
    pub window: Popup,
    scene: PanelScene,
    reserved: Reserved,
    pub rect: Rect,
    scale: f32,
    pub state: State,
    pub zones: Vec<(Area, Command)>,
    painted: Option<(State, Rect)>,
}

impl TopBar {
    pub fn new(compositor: &Compositor) -> Result<Self> {
        let window = Popup::create(false).context("creating the top bar")?;
        let scene = PanelScene::new(compositor, window.hwnd).context("creating the top bar")?;
        let state = State { online: true, ..Default::default() };
        let reserved = Reserved::default();
        Ok(Self { window, scene, reserved, rect: Rect::default(), scale: 1.0, state, zones: vec![], painted: None })
    }

    pub fn place(&mut self, gpu: &Gpu, look: Look, screen: Rect, bright: bool) -> Result<()> {
        let h = (HEIGHT * look.scale).round() as i32;
        self.rect = self.reserved.set(self.window.hwnd, Rect { h, ..screen }, true, false);
        self.scale = look.scale;
        self.state.dark_text = bright;
        self.window.show(self.rect, false);
        self.scene.animate(true, (0.0, 0.0), Duration::ZERO)?;
        self.tick(gpu)
    }

    pub fn explorer_restarted(&self) {
        self.reserved.forget();
    }

    /// Makes way for full-screen games and videos.
    pub fn set_visible(&self, visible: bool) {
        if visible != self.window.is_visible() {
            if visible { self.window.show(self.rect, false) } else { self.window.hide() }
        }
    }

    fn tick(&mut self, gpu: &Gpu) -> Result<()> {
        (self.state.time, self.state.date) = system::clock_text();
        self.state.battery = system::battery();
        // Once a minute, exactly when the clock changes.
        self.window.set_timer(TIMER_CLOCK, system::milliseconds_to_next_minute());
        self.repaint(gpu)
    }

    pub fn repaint(&mut self, gpu: &Gpu) -> Result<()> {
        if self.painted.as_ref().is_some_and(|p| p.0 == self.state && p.1 == self.rect) || self.rect.w == 0 {
            return Ok(());
        }
        let (state, width) = (self.state.clone(), self.rect.w as f32 / self.scale);
        let mut zones = vec![];
        self.scene.paint(gpu, (self.rect.w, self.rect.h), self.scale, |c| zones = paint(c, width, &state))?;
        self.zones = zones;
        self.painted = Some((state, self.rect));
        Ok(())
    }

    fn command_at(&self, x: i32, y: i32) -> Option<Command> {
        let p = (x as f32 / self.scale, y as f32 / self.scale);
        // The very edge counts too, so a flick of the mouse to the top hits.
        self.zones.iter().find(|z| z.0.contains((p.0, p.1.clamp(3.0, HEIGHT - 4.0)))).map(|z| z.1)
    }

    pub fn handle(&mut self, gpu: &Gpu, e: Event) -> Result<Option<Command>> {
        match e {
            Event::Timer(TIMER_CLOCK) => self.tick(gpu)?,
            Event::PointerMoved { x, y } => {
                self.state.hovered = self.command_at(x, y);
                self.repaint(gpu)?;
            }
            Event::PointerLeft => {
                self.state.hovered = None;
                self.repaint(gpu)?;
            }
            Event::Click { x, y } => return Ok(self.command_at(x, y)),
            _ => {}
        }
        Ok(None)
    }
}
