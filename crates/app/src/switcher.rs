//! Live previews of open windows: Alt+Tab, and the windows of one app above the dock.
use crate::popover::{Look, Popover, TIMER_HIDE};
use anyhow::Result;
use marsa_core::cards::{self, Card};
use marsa_core::layout::Rect;
use marsa_platform::event::Event;
use marsa_platform::icon::IconPixels;
use marsa_platform::thumbs::{self, Thumbs};
use marsa_platform::worker::{Done, Job, Worker};
use marsa_platform::{apps, keyhook};
use marsa_ui::canvas::{Align, Area, Canvas, WHITE, glyph, white};
use marsa_ui::{Compositor, Gpu};
use std::collections::HashMap;
use std::rc::Rc;

pub const TIMER_SHOW: usize = 1;
/// A quick Alt+Tab switches without showing anything.
pub const SHOW_AFTER_MS: u32 = 110;
const MAX_WINDOWS: usize = 24;
const ICON: f32 = 18.0;

pub struct Entry {
    pub window: isize,
    pub title: String,
    /// Where the icon comes from.
    pub path: String,
    pub icon: Option<Rc<IconPixels>>,
}

pub fn paint(c: &Canvas, cards: &[Card], entries: &[Entry], selected: usize, closable: bool) {
    for (i, (card, e)) in cards.iter().zip(entries).enumerate() {
        let a = Area::new(card.x, card.y, card.w, card.h);
        c.fill(a, 14.0, white(if i == selected { 0.3 } else { 0.08 }));
        if i == selected {
            c.outline(a, 14.0, 2.0, white(0.9));
        }
        let middle = a.y + cards::HEAD / 2.0;
        let icon = Area::new(a.x + 9.0, middle - ICON / 2.0, ICON, ICON);
        if let Some(p) = &e.icon {
            c.picture(icon, p.width, p.height, &p.bgra);
            // Seen when a window has no live picture, such as some minimized ones.
            let p2 = preview(card);
            let s = 48.0;
            c.picture(Area::new(p2.x + (p2.w - s) / 2.0, p2.y + (p2.h - s) / 2.0, s, s), p.width, p.height, &p.bgra);
        }
        let close = if closable { 26.0 } else { 0.0 };
        let text = Area::new(a.x + 33.0, a.y, a.w - 41.0 - close, cards::HEAD);
        c.text(text, &e.title, 12.0, i == selected, Align::Left, WHITE);
        if closable && i == selected {
            c.glyph(close_button(card).center(), glyph::CLOSE, 9.0, WHITE);
        }
    }
}

fn preview(card: &Card) -> Area {
    Area::new(card.x + cards::INSET, card.y + cards::HEAD, card.w - 2.0 * cards::INSET, cards::PREVIEW)
}

fn close_button(card: &Card) -> Area {
    Area::new(card.x + card.w - 30.0, card.y + 3.0, 26.0, 26.0)
}

pub struct Switcher {
    pub panel: Popover,
    pub thumbs: Thumbs,
    entries: Vec<Entry>,
    cards: Vec<Card>,
    size: (f32, f32),
    selected: usize,
    /// Pictures fetched so far; they are small and the same apps come up all day.
    icons: HashMap<String, Rc<IconPixels>>,
    /// Prepared and waiting to be shown.
    ready: bool,
    /// True above the dock, false for Alt+Tab.
    pub over_dock: bool,
}

impl Switcher {
    pub fn new(compositor: &Compositor, look: Look) -> Result<Self> {
        let panel = Popover::new(compositor, look, false, 3)?;
        let thumbs = Thumbs::new(&panel.window)?;
        let icons = HashMap::new();
        let (entries, cards) = (vec![], vec![]);
        Ok(Self { panel, thumbs, entries, cards, size: (0.0, 0.0), selected: 0, icons, ready: false, over_dock: false })
    }

    pub fn is_for(&self, window: isize) -> bool {
        window == self.panel.window.id() || window == self.thumbs.window.id()
    }

    /// Chooses the windows, given with their app's path. Nothing shows yet.
    pub fn set(&mut self, windows: Vec<(isize, String)>, over_dock: bool) {
        self.over_dock = over_dock;
        self.selected = 0;
        self.entries = windows
            .into_iter()
            .take(MAX_WINDOWS)
            .map(|(window, path)| Entry {
                window,
                title: thumbs::title(window),
                icon: self.icons.get(&path).cloned(),
                path,
            })
            .collect();
    }

    pub fn is_empty(&self) -> bool {
        self.entries.is_empty()
    }

    pub fn windows(&self) -> Vec<isize> {
        self.entries.iter().map(|e| e.window).collect()
    }

    /// Does all the work that takes time, but shows nothing yet. `anchor`: middle of the
    /// lower edge above the dock, or `None` for mid-screen.
    pub fn prepare(
        &mut self,
        gpu: &Gpu,
        worker: &Worker,
        look: Look,
        screen: Rect,
        anchor: Option<(i32, i32)>,
    ) -> Result<()> {
        // Old previews must not end up in the picture behind the new ones.
        self.thumbs.clear();
        let aspects: Vec<f32> = self.entries.iter().map(|e| thumbs::aspect(e.window)).collect();
        let k = look.scale;
        (self.cards, self.size) = cards::layout(&aspects, (screen.w as f32 / k * 0.88).min(1400.0));
        let (w, h) = ((self.size.0 * k).ceil() as i32, (self.size.1 * k).ceil() as i32);
        let (x, y) = match anchor {
            Some((x, bottom)) => {
                let margin = (8.0 * k) as i32;
                let right = screen.x + screen.w - w - margin;
                ((x - w / 2).min(right).max(screen.x + margin), bottom - h)
            }
            None => (screen.x + (screen.w - w) / 2, screen.y + (screen.h - h) / 2),
        };
        let origin = if anchor.is_some() { (w as f32 / 2.0, h as f32) } else { (w as f32 / 2.0, h as f32 / 2.0) };
        self.panel.prepare(Rect { x, y, w, h }, origin, look, look.style.blur.max(9.0))?;
        self.panel.set_glass(gpu, &[(Area::new(0.0, 0.0, self.size.0, self.size.1), 24.0)], 0.42)?;
        for e in &self.entries {
            if e.icon.is_none() {
                worker.ask(Job::Icon(e.path.clone(), (48.0 * k) as i32));
            }
        }
        self.ready = true;
        self.repaint(gpu)
    }

    pub fn show(&mut self) -> Result<()> {
        if !std::mem::take(&mut self.ready) {
            return Ok(());
        }
        self.panel.show()?;
        let windows = self.entries.iter().map(|e| e.window);
        let places: Vec<(isize, Rect)> = windows.zip(self.preview_areas()).collect();
        self.thumbs.show(self.panel.rect(), &places);
        Ok(())
    }

    /// Where the live pictures go, in pixels.
    fn preview_areas(&self) -> Vec<Rect> {
        let k = self.panel.look.scale;
        let px = |v: f32| (v * k).round() as i32;
        let area = |c: &Card| {
            let p = preview(c);
            Rect { x: px(p.x), y: px(p.y), w: px(p.w), h: px(p.h) }
        };
        self.cards.iter().map(area).collect()
    }

    /// Takes a window out and keeps the rest open. The next one moves to the same place, so
    /// that several can be closed without moving the mouse.
    fn remove(&mut self, gpu: &Gpu, i: usize) -> Result<()> {
        self.entries.remove(i);
        self.cards.pop();
        if self.entries.is_empty() {
            keyhook::finished();
            return self.close();
        }
        self.thumbs.remove(i, &self.preview_areas());
        self.selected = self.selected.min(self.entries.len() - 1);
        self.repaint(gpu)
    }

    /// Drops windows that were closed elsewhere meanwhile.
    pub fn keep_only(&mut self, gpu: &Gpu, open: &[isize]) -> Result<()> {
        while self.panel.is_open()
            && let Some(i) = self.entries.iter().position(|e| !open.contains(&e.window))
        {
            self.remove(gpu, i)?;
        }
        Ok(())
    }

    /// Middle of the button that closes a window, in pixels, for the tests.
    pub fn close_point(&self, i: usize) -> Option<(i32, i32)> {
        let (x, y) = close_button(self.cards.get(i)?).center();
        let k = self.panel.look.scale;
        Some(((x * k) as i32, (y * k) as i32))
    }

    pub fn close(&mut self) -> Result<()> {
        self.ready = false;
        self.thumbs.clear();
        self.panel.close()
    }

    pub fn repaint(&mut self, gpu: &Gpu) -> Result<()> {
        let (cards, entries, selected, dock) = (&self.cards, &self.entries, self.selected, self.over_dock);
        self.panel.paint(gpu, |c| paint(c, cards, entries, selected, dock))
    }

    pub fn step(&mut self, gpu: &Gpu, by: i32) -> Result<()> {
        if !self.entries.is_empty() {
            self.selected = (self.selected as i32 + by).rem_euclid(self.entries.len() as i32) as usize;
            if self.panel.is_open() || self.ready {
                self.repaint(gpu)?;
            }
        }
        Ok(())
    }

    /// Goes to the selected window.
    pub fn choose(&mut self) -> Result<()> {
        let window = self.entries.get(self.selected).map(|e| e.window);
        self.close()?;
        if let Some(w) = window {
            apps::switch_to(w);
        }
        Ok(())
    }

    /// Takes an icon. Returns whether the panel has to be drawn again.
    pub fn receive(&mut self, done: &Done) -> bool {
        if let Done::Icon(path, Some(p)) = done
            && self.entries.iter().any(|e| e.path == *path && e.icon.is_none())
        {
            let icon = Rc::new(IconPixels { width: p.width, height: p.height, bgra: p.bgra.clone() });
            if self.icons.len() > 60 {
                self.icons.clear();
            }
            self.icons.insert(path.clone(), icon.clone());
            self.entries.iter_mut().filter(|e| e.path == *path).for_each(|e| e.icon = Some(icon.clone()));
            return self.panel.is_open();
        }
        false
    }

    fn card_at(&self, x: i32, y: i32) -> Option<usize> {
        let p = self.panel.point(x, y);
        self.cards.iter().position(|c| Area::new(c.x, c.y, c.w, c.h).contains(p))
    }

    pub fn handle(&mut self, gpu: &Gpu, e: Event) -> Result<()> {
        match e {
            Event::Timer(TIMER_HIDE) => self.panel.finish_closing()?,
            _ if !self.panel.is_open() => {}
            Event::PointerMoved { x, y } => {
                if let Some(i) = self.card_at(x, y).filter(|i| *i != self.selected) {
                    self.selected = i;
                    self.repaint(gpu)?;
                }
            }
            Event::Click { x, y } => {
                if let Some(i) = self.card_at(x, y) {
                    self.selected = i;
                    if self.over_dock && close_button(&self.cards[i]).contains(self.panel.point(x, y)) {
                        apps::close(self.entries[i].window);
                        return self.remove(gpu, i);
                    }
                    keyhook::finished();
                    self.choose()?;
                }
            }
            Event::MiddleClick { x, y } => {
                if let Some(i) = self.card_at(x, y) {
                    apps::close(self.entries[i].window);
                    self.remove(gpu, i)?;
                }
            }
            _ => {}
        }
        Ok(())
    }
}
