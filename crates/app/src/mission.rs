//! Overview: every window of one screen side by side.
use crate::popover::{Accent, Look};
use anyhow::{Context, Result};
use marsa_core::expose;
use marsa_core::glass::Image;
use marsa_core::layout::Rect;
use marsa_platform::backdrop::Wallpaper;
use marsa_platform::event::Event;
use marsa_platform::icon::IconPixels;
use marsa_platform::popup::Popup;
use marsa_platform::thumbs::{self, Thumbs};
use marsa_platform::window::{MonitorArea, monitor_of};
use marsa_platform::worker::{Done, Job, Worker};
use marsa_platform::{apps, keyhook, tile};
use marsa_ui::canvas::{Align, Area, Canvas, WHITE, white};
use marsa_ui::{Compositor, Gpu, PanelScene};
use std::collections::HashMap;
use std::rc::Rc;
use std::time::{Duration, Instant};

const OPEN: f32 = 0.30;
const CLOSE: f32 = 0.24;
/// Room under each window for its name.
const LABEL: f32 = 38.0;
const GAP: f32 = 34.0;
/// The wallpaper is only a soft background here.
const COARSE: i32 = 4;

struct Entry {
    window: isize,
    title: String,
    path: String,
    icon: Option<Rc<IconPixels>>,
    /// On the desktop, and spread out. Both relative to our window.
    real: Rect,
    spread: Rect,
}

#[derive(Clone, Copy, PartialEq)]
enum Phase {
    Hidden,
    Opening(Instant),
    Open,
    Closing(Instant),
}

pub struct Mission {
    pub window: Popup,
    scene: PanelScene,
    pub thumbs: Thumbs,
    entries: Vec<Entry>,
    phase: Phase,
    selected: Option<usize>,
    look: Look,
    rect: Rect,
    icons: HashMap<String, Rc<IconPixels>>,
    background: Option<(Wallpaper, (i32, i32), Image)>,
}

/// Draws names and the frame around the chosen window. Everything at 100% scaling.
pub fn paint(c: &Canvas, windows: &[(Area, &str, Option<&IconPixels>)], selected: Option<usize>, accent: Accent) {
    for (i, (a, title, icon)) in windows.iter().enumerate() {
        let chosen = selected == Some(i);
        if chosen {
            c.outline(a.inset(-6.0), 12.0, 3.0, accent.fill);
        }
        let room = (a.w + 20.0).max(120.0);
        let picture = if icon.is_some() { 24.0 } else { 0.0 };
        let text = c.text_width(title, 13.0, true).ceil().min(room - picture - 24.0) + 1.0;
        let w = text + picture + 22.0;
        let pill = Area::new(a.x + (a.w - w) / 2.0, a.y + a.h + 9.0, w, 26.0);
        c.fill(pill, 13.0, if chosen { accent.fill } else { [0.05, 0.06, 0.09, 0.62] });
        if let Some(p) = icon {
            c.picture(Area::new(pill.x + 9.0, pill.y + 4.0, 18.0, 18.0), p.width, p.height, &p.bgra);
        }
        let area = Area::new(pill.x + 11.0 + picture, pill.y, text, pill.h);
        c.text(area, title, 13.0, true, Align::Left, if chosen { accent.text } else { white(0.97) });
    }
}

impl Mission {
    pub fn new(compositor: &Compositor, look: Look) -> Result<Self> {
        let window = Popup::create(true).context("creating Overview")?;
        let scene = PanelScene::new(compositor, window.hwnd)?;
        let thumbs = Thumbs::new(&window)?;
        Ok(Self {
            window,
            scene,
            thumbs,
            entries: vec![],
            phase: Phase::Hidden,
            selected: None,
            look,
            rect: Rect::default(),
            icons: HashMap::new(),
            background: None,
        })
    }

    pub fn is_for(&self, window: isize) -> bool {
        window == self.window.id() || window == self.thumbs.window.id()
    }

    pub fn is_open(&self) -> bool {
        matches!(self.phase, Phase::Opening(_) | Phase::Open)
    }

    /// Needs `frame` again and again.
    pub fn is_moving(&self) -> bool {
        matches!(self.phase, Phase::Opening(_) | Phase::Closing(_))
    }

    /// Where windows are now, for the tests: names and areas on the screen.
    pub fn places(&self) -> Vec<(isize, Rect)> {
        self.entries.iter().map(|e| (e.window, e.spread.offset(self.rect.x, self.rect.y))).collect()
    }

    /// `windows` come front to back with their app's path.
    pub fn open(
        &mut self,
        gpu: &Gpu,
        worker: &Worker,
        look: Look,
        area: MonitorArea,
        windows: Vec<(isize, String)>,
    ) -> Result<()> {
        if self.phase != Phase::Hidden {
            self.hide()?;
        }
        let (full, work, k) = (area.full, area.work, look.scale);
        (self.look, self.rect, self.selected) = (look, full, None);
        let here = |r: Rect| r.offset(-full.x, -full.y);
        self.entries = windows
            .into_iter()
            .filter(|(w, _)| !apps::is_minimized(*w) && monitor_of(*w).id == area.id)
            .map(|(window, path)| Entry {
                window,
                title: thumbs::title(window),
                icon: self.icons.get(&path).cloned(),
                path,
                real: here(tile::frame(window)),
                spread: Rect::default(),
            })
            .filter(|e| e.real.w > 0 && e.real.h > 0)
            .collect();
        let px = |v: f32| (v * k) as i32;
        let margin = px(28.0);
        let room = here(work);
        let room = Rect { x: room.x + margin, y: room.y + margin, w: room.w - 2 * margin, h: room.h - margin };
        let real: Vec<Rect> = self.entries.iter().map(|e| e.real).collect();
        let places = expose::spread(&real, room, px(GAP), px(LABEL));
        self.entries.iter_mut().zip(places).for_each(|(e, p)| e.spread = p);
        let mut asked: Vec<&str> = vec![];
        for e in &self.entries {
            if e.icon.is_none() && !asked.contains(&e.path.as_str()) {
                asked.push(&e.path);
                worker.ask(Job::Icon(e.path.clone(), px(36.0)));
            }
        }

        self.paint_background(gpu)?;
        self.scene.animate(true, (0.0, 0.0), Duration::ZERO)?;
        // Lets us take the keyboard even if the mouse alone opened this.
        keyhook::press_nothing();
        self.window.show(full, true);
        let handles: Vec<isize> = self.entries.iter().map(|e| e.window).collect();
        self.thumbs.open(full, &handles);
        self.put(0.0);
        self.phase = Phase::Opening(Instant::now());
        if !look.animate {
            self.finish_opening(gpu)?;
        }
        Ok(())
    }

    fn paint_background(&mut self, gpu: &Gpu) -> Result<()> {
        let (w, h) = (self.rect.w, self.rect.h);
        let now = Wallpaper::current();
        if self.background.as_ref().is_none_or(|b| b.0 != now || b.1 != (w, h)) {
            let small = (w / COARSE, h / COARSE);
            let mut image = now.part(small, Rect { x: 0, y: 0, w: small.0, h: small.1 });
            image.blur(5.0 * self.look.scale / COARSE as f32);
            for p in &mut image.px {
                (0..3).for_each(|c| p[c] = (p[c] as u32 * 3 / 4) as u8);
            }
            self.background = Some((now, (w, h), image));
        }
        let image = self.background.as_ref().map(|b| &b.2);
        self.scene.set_glass(gpu, image, Some((w as f32, h as f32, 0.0)))?;
        Ok(())
    }

    /// Moves the pictures; 0 = where the windows really are, 1 = spread out.
    fn put(&self, t: f32) {
        let mix = |a: i32, b: i32| a + ((b - a) as f32 * t).round() as i32;
        for (i, e) in self.entries.iter().enumerate() {
            let (a, b) = (e.real, e.spread);
            self.thumbs.place(i, Rect { x: mix(a.x, b.x), y: mix(a.y, b.y), w: mix(a.w, b.w), h: mix(a.h, b.h) });
        }
    }

    /// The next step of the animation.
    pub fn frame(&mut self, gpu: &Gpu) -> Result<()> {
        let ease = |t: f32| 1.0 - (1.0 - t).powi(4);
        match self.phase {
            Phase::Opening(since) => {
                let t = since.elapsed().as_secs_f32() / OPEN;
                if t < 1.0 { self.put(ease(t)) } else { self.finish_opening(gpu)? }
            }
            Phase::Closing(since) => {
                let t = since.elapsed().as_secs_f32() / CLOSE;
                if t < 1.0 { self.put(1.0 - ease(t)) } else { self.hide()? }
            }
            _ => {}
        }
        Ok(())
    }

    fn finish_opening(&mut self, gpu: &Gpu) -> Result<()> {
        self.put(1.0);
        self.phase = Phase::Open;
        self.repaint(gpu)?;
        let time = if self.look.animate { Duration::from_millis(140) } else { Duration::ZERO };
        self.scene.fade_contents(time)?;
        Ok(())
    }

    fn repaint(&mut self, gpu: &Gpu) -> Result<()> {
        let k = self.look.scale;
        let area = |r: Rect| Area::new(r.x as f32 / k, r.y as f32 / k, r.w as f32 / k, r.h as f32 / k);
        let windows: Vec<_> =
            self.entries.iter().map(|e| (area(e.spread), e.title.as_str(), e.icon.as_deref())).collect();
        let (selected, size, accent) = (self.selected, (self.rect.w, self.rect.h), self.look.accent);
        self.scene.paint(gpu, size, k, |c| {
            if windows.is_empty() {
                let all = Area::new(0.0, 0.0, size.0 as f32 / k, size.1 as f32 / k);
                c.text(all, "No open windows here", 20.0, true, Align::Center, WHITE);
            }
            paint(c, &windows, selected, accent);
        })?;
        Ok(())
    }

    /// Everything flies back. `choice` comes to the front.
    pub fn close(&mut self, choice: Option<usize>) -> Result<()> {
        if !self.is_open() {
            return Ok(());
        }
        if let Some((i, window)) = choice.and_then(|i| Some((i, self.entries.get(i)?.window))) {
            self.thumbs.bring_forward(i, window);
            // The real one comes forward behind our picture of it.
            apps::switch_to(window);
        }
        if self.look.animate {
            // Names would stay behind.
            self.scene.clear_contents()?;
            self.put(1.0);
            self.phase = Phase::Closing(Instant::now());
        } else {
            self.hide()?;
        }
        Ok(())
    }

    fn hide(&mut self) -> Result<()> {
        self.phase = Phase::Hidden;
        self.window.hide();
        self.thumbs.clear();
        self.entries.clear();
        self.scene.clear()?;
        Ok(())
    }

    pub fn receive(&mut self, gpu: &Gpu, done: &Done) -> Result<()> {
        if let Done::Icon(path, Some(p)) = done
            && self.entries.iter().any(|e| e.path == *path && e.icon.is_none())
        {
            let icon = Rc::new(IconPixels { width: p.width, height: p.height, bgra: p.bgra.clone() });
            if self.icons.len() > 60 {
                self.icons.clear();
            }
            self.icons.insert(path.clone(), icon.clone());
            self.entries.iter_mut().filter(|e| e.path == *path).for_each(|e| e.icon = Some(icon.clone()));
            if self.phase == Phase::Open {
                self.repaint(gpu)?;
            }
        }
        Ok(())
    }

    fn at(&self, x: i32, y: i32) -> Option<usize> {
        let label = (LABEL * self.look.scale) as i32;
        self.entries.iter().position(|e| {
            let r = e.spread;
            (r.x..r.x + r.w).contains(&x) && (r.y..r.y + r.h + label).contains(&y)
        })
    }

    fn select(&mut self, gpu: &Gpu, i: Option<usize>) -> Result<()> {
        if i != self.selected {
            self.selected = i;
            if self.phase == Phase::Open {
                self.repaint(gpu)?;
            }
        }
        Ok(())
    }

    pub fn handle(&mut self, gpu: &Gpu, e: Event) -> Result<()> {
        if !self.is_open() {
            return Ok(());
        }
        match e {
            Event::Deactivated | Event::Key { code: 0x1B, .. } => self.close(None)?,
            Event::PointerMoved { x, y } => self.select(gpu, self.at(x, y))?,
            Event::Click { x, y } => self.close(self.at(x, y))?,
            Event::Key { code: 0x0D | 0x20, .. } => self.close(self.selected)?,
            // Arrows and Tab, in reading order.
            Event::Key { code: code @ (0x25..=0x28 | 0x09), .. } if !self.entries.is_empty() => {
                let mut order: Vec<usize> = (0..self.entries.len()).collect();
                order.sort_by_key(|i| {
                    (self.entries[*i].spread.y + self.entries[*i].spread.h / 2, self.entries[*i].spread.x)
                });
                let now = self.selected.and_then(|s| order.iter().position(|i| *i == s));
                let n = order.len();
                let next = match (now, matches!(code, 0x25 | 0x26)) {
                    (None, back) => {
                        if back {
                            n - 1
                        } else {
                            0
                        }
                    }
                    (Some(i), back) => (i + if back { n - 1 } else { 1 }) % n,
                };
                self.select(gpu, Some(order[next]))?;
            }
            _ => {}
        }
        Ok(())
    }
}
