//! The pill in the middle of the top bar: the current song, and the volume for a moment
//! whenever it changes.
use crate::popover::Look;
use anyhow::{Context, Result};
use marsa_core::layout::Rect;
use marsa_platform::event::Event;
use marsa_platform::popup::Popup;
use marsa_platform::worker::{Job, MediaKey, Track, Worker};
use marsa_ui::canvas::{Align, Area, Canvas, WHITE, glyph, white};
use marsa_ui::{Compositor, Gpu, PanelScene};
use std::time::Duration;

const TIMER_VOLUME: usize = 1;
const TIMER_SHRINK: usize = 2;
const VOLUME_MS: u32 = 1_600;
const BLACK: [f32; 4] = [0.0, 0.0, 0.0, 1.0];

#[derive(Clone, Debug, PartialEq)]
pub enum Face {
    Volume(f32),
    Song(Track),
    /// With artist and buttons, while the mouse is over it.
    Player(Track),
}

impl Face {
    pub fn size(&self) -> (f32, f32) {
        match self {
            Self::Volume(_) => (216.0, 26.0),
            Self::Song(_) => (230.0, 26.0),
            Self::Player(_) => (320.0, 96.0),
        }
    }
}

fn button(key: MediaKey) -> Area {
    let x = match key {
        MediaKey::Previous => 108.0,
        MediaKey::PlayPause => 160.0,
        MediaKey::Next => 212.0,
    };
    Area::new(x - 18.0, 54.0, 36.0, 36.0)
}

pub fn paint(c: &Canvas, face: &Face) {
    let (w, h) = face.size();
    let whole = Area::new(0.0, 0.0, w, h);
    c.fill(whole, if h > 40.0 { 26.0 } else { h / 2.0 }, BLACK);
    match face {
        Face::Volume(v) => {
            c.glyph((20.0, h / 2.0), if *v <= 0.0 { glyph::MUTE } else { glyph::VOLUME }, 13.0, WHITE);
            let bar = Area::new(38.0, h / 2.0 - 2.5, w - 88.0, 5.0);
            c.fill(bar, 2.5, white(0.25));
            c.fill(Area::new(bar.x, bar.y, (bar.w * v).max(5.0), 5.0), 2.5, WHITE);
            let text = format!("{:.0}", v * 100.0);
            c.text(Area::new(w - 46.0, 0.0, 32.0, h), &text, 12.0, true, Align::Right, WHITE);
        }
        Face::Song(t) => {
            c.glyph((19.0, h / 2.0), glyph::MUSIC, 12.0, [0.98, 0.35, 0.5, 1.0]);
            c.text(Area::new(34.0, 0.0, w - 70.0, h), &t.title, 12.0, true, Align::Left, WHITE);
            for (i, tall) in [7.0, 12.0, 9.0].into_iter().enumerate() {
                let x = w - 26.0 + i as f32 * 5.0;
                c.fill(Area::new(x, (h - tall) / 2.0, 3.0, tall), 1.5, [0.98, 0.35, 0.5, 1.0]);
            }
        }
        Face::Player(t) => {
            c.text(Area::new(20.0, 8.0, w - 40.0, 22.0), &t.title, 14.0, true, Align::Center, WHITE);
            c.text(Area::new(20.0, 29.0, w - 40.0, 18.0), &t.artist, 12.0, false, Align::Center, white(0.65));
            c.glyph(button(MediaKey::Previous).center(), glyph::PREVIOUS, 16.0, WHITE);
            let play = if t.playing { glyph::PAUSE } else { glyph::PLAY };
            c.glyph(button(MediaKey::PlayPause).center(), play, 20.0, WHITE);
            c.glyph(button(MediaKey::Next).center(), glyph::NEXT, 16.0, WHITE);
        }
    }
}

pub struct Island {
    pub window: Popup,
    scene: PanelScene,
    track: Option<Track>,
    volume: Option<f32>,
    hovered: bool,
    pub shown: Option<Face>,
    look: Look,
    bar: Rect,
    rect: Rect,
}

impl Island {
    pub fn new(compositor: &Compositor, look: Look) -> Result<Self> {
        let window = Popup::create(false).context("creating the island")?;
        let scene = PanelScene::new(compositor, window.hwnd).context("creating the island")?;
        let (track, volume, shown) = (None, None, None);
        Ok(Self {
            window,
            scene,
            track,
            volume,
            hovered: false,
            shown,
            look,
            bar: Rect::default(),
            rect: Rect::default(),
        })
    }

    /// `bar` is the top bar it sits in.
    pub fn place(&mut self, gpu: &Gpu, look: Look, bar: Rect) -> Result<()> {
        let moved = self.bar != bar || self.look.scale != look.scale;
        (self.look, self.bar) = (look, bar);
        if moved {
            self.shown = None;
        } else if self.shown.is_some() {
            // Placing the top bar put it above us.
            self.window.show(self.rect, false);
        }
        self.update(gpu)
    }

    pub fn set_track(&mut self, gpu: &Gpu, track: Option<Track>) -> Result<()> {
        self.track = track;
        self.update(gpu)
    }

    pub fn show_volume(&mut self, gpu: &Gpu, volume: f32) -> Result<()> {
        self.volume = Some(volume);
        self.window.set_timer(TIMER_VOLUME, VOLUME_MS);
        self.update(gpu)
    }

    pub fn hide(&mut self, gpu: &Gpu) -> Result<()> {
        (self.volume, self.track, self.hovered) = (None, None, false);
        self.update(gpu)
    }

    fn update(&mut self, gpu: &Gpu) -> Result<()> {
        // Paused music only stays while the mouse is on it.
        let song = self.track.clone().filter(|t| t.playing || self.hovered);
        let face = match (self.volume, song) {
            (Some(v), _) => Some(Face::Volume(v)),
            (_, Some(t)) if self.hovered => Some(Face::Player(t)),
            (_, Some(t)) => Some(Face::Song(t)),
            _ => None,
        };
        if face == self.shown || self.bar.w == 0 {
            return Ok(());
        }
        let before = self.shown.as_ref().map(Face::size);
        self.shown = face;
        let Some(face) = &self.shown else {
            self.window.hide();
            self.scene.clear()?;
            return Ok(());
        };
        let k = self.look.scale;
        let (w, h) = face.size();
        let size = ((w * k).round() as i32, (h * k).round() as i32);
        self.scene.paint(gpu, size, k, |c| paint(c, face))?;
        if before != Some(face.size()) {
            let time = if self.look.animate { Duration::from_millis(260) } else { Duration::ZERO };
            self.scene.animate(true, (size.0 as f32 / 2.0, 0.0), time)?;
            let top = self.bar.y + (2.0 * k) as i32;
            let x = self.bar.x + (self.bar.w - size.0) / 2;
            self.rect = Rect { x, y: top, w: size.0, h: size.1 };
            self.window.show(self.rect, false);
        }
        Ok(())
    }

    pub fn handle(&mut self, gpu: &Gpu, worker: &Worker, e: Event) -> Result<()> {
        match e {
            Event::Timer(TIMER_VOLUME) => self.volume = None,
            Event::Timer(TIMER_SHRINK) => self.hovered = false,
            Event::PointerMoved { .. } => {
                self.hovered = true;
                // Leaving is not always reported when the window changes size.
                self.window.set_timer(TIMER_SHRINK, 4_000);
            }
            Event::PointerLeft => self.window.set_timer(TIMER_SHRINK, 350),
            Event::Click { x, y } if matches!(self.shown, Some(Face::Player(_))) => {
                let p = (x as f32 / self.look.scale, y as f32 / self.look.scale);
                let keys = [MediaKey::Previous, MediaKey::PlayPause, MediaKey::Next];
                if let Some(key) = keys.into_iter().find(|k| button(*k).contains(p)) {
                    worker.ask(Job::MediaKey(key));
                }
            }
            _ => return Ok(()),
        }
        self.update(gpu)
    }
}
