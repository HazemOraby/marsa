//! The search box: apps, calculations, commands, copied text, the web.
use crate::popover::{Look, Popover, TIMER_HIDE};
use anyhow::Result;
use marsa_core::command::{self, Command};
use marsa_core::layout::Rect;
use marsa_core::search::{AppEntry, Hit, MAX_HITS, Searcher};
use marsa_platform::event::Event;
use marsa_platform::icon::IconPixels;
use marsa_platform::system;
use marsa_platform::worker::{Done, Job, Worker};
use marsa_ui::canvas::{Align, Area, Canvas, WHITE, glyph, white};
use marsa_ui::{Compositor, Gpu};
use std::collections::HashMap;
use std::rc::Rc;
use std::time::{Duration, Instant};

pub const WIDTH: f32 = 620.0;
const HEAD: f32 = 60.0;
const ROW: f32 = 46.0;
const PAD: f32 = 8.0;
const ICON: f32 = 28.0;
/// Newly installed apps show up after this long at the latest.
const APPS_AGE: Duration = Duration::from_secs(600);
const MAX_CLIPS: usize = 20;
const MAX_RECENT: usize = 20;

pub fn height(rows: usize) -> f32 {
    if rows == 0 { HEAD } else { HEAD + rows as f32 * ROW + PAD }
}

fn row(i: usize) -> Area {
    Area::new(PAD, HEAD + i as f32 * ROW, WIDTH - 2.0 * PAD, ROW - 2.0)
}

pub enum Picture {
    Glyph(char),
    Icon(Option<Rc<IconPixels>>),
}

pub struct Line {
    pub title: String,
    pub detail: String,
    pub picture: Picture,
}

pub fn paint(c: &Canvas, text: &str, lines: &[Line], selected: usize) {
    c.glyph((32.0, HEAD / 2.0), glyph::SEARCH, 20.0, white(0.85));
    let field = Area::new(58.0, 0.0, WIDTH - 78.0, HEAD);
    if text.is_empty() {
        c.text(field, "Search apps, calculate, or type a command", 20.0, false, Align::Left, white(0.55));
    } else {
        // The end being typed must stay visible.
        let mut shown = text;
        while c.text_width(shown, 20.0, false) > field.w - 8.0 {
            shown = &shown[shown.chars().next().map_or(0, char::len_utf8)..];
        }
        c.text(field, shown, 20.0, false, Align::Left, WHITE);
    }
    let caret = if text.is_empty() { 0.0 } else { c.text_width(text, 20.0, false).min(field.w - 8.0) + 1.0 };
    c.fill(Area::new(field.x + caret, HEAD / 2.0 - 12.0, 2.0, 24.0), 1.0, [0.35, 0.72, 1.0, 1.0]);

    if !lines.is_empty() {
        c.fill(Area::new(16.0, HEAD - 3.0, WIDTH - 32.0, 1.0), 0.0, white(0.16));
    }
    for (i, line) in lines.iter().enumerate() {
        let a = row(i);
        if i == selected {
            c.fill(a, 12.0, white(0.2));
        }
        let middle = (a.x + 26.0, a.y + a.h / 2.0);
        match &line.picture {
            Picture::Glyph(g) => c.glyph(middle, *g, 19.0, WHITE),
            Picture::Icon(Some(p)) => {
                let area = Area::new(middle.0 - ICON / 2.0, middle.1 - ICON / 2.0, ICON, ICON);
                c.picture(area, p.width, p.height, &p.bgra);
            }
            Picture::Icon(None) => c.glyph(middle, glyph::APP, 19.0, white(0.5)),
        }
        let detail = c.text_width(&line.detail, 12.0, false).min(220.0) + 4.0;
        let title = Area::new(a.x + 54.0, a.y, a.w - 54.0 - detail - 28.0, a.h);
        c.text(title, &line.title, 14.5, i == selected, Align::Left, WHITE);
        c.text(
            Area::new(a.x + a.w - detail - 14.0, a.y, detail, a.h),
            &line.detail,
            12.0,
            false,
            Align::Right,
            white(0.62),
        );
    }
}

/// What the user chose.
pub enum Choice {
    Open(String),
    Run(Command),
    Copy(String),
    Web(String),
}

pub struct Finder {
    pub panel: Popover,
    searcher: Searcher,
    pub apps: Vec<AppEntry>,
    apps_read: Option<Instant>,
    icons: HashMap<String, Option<Rc<IconPixels>>>,
    recent: Vec<String>,
    /// Newest first, kept in memory only.
    clips: Vec<String>,
    /// Our own copies should not count as new.
    ignore_clip: Option<String>,
    pub text: String,
    pub hits: Vec<Hit>,
    selected: usize,
    /// The dangerous command waiting for a second Enter.
    armed: Option<Command>,
    rows: usize,
}

impl Finder {
    pub fn new(compositor: &Compositor, look: Look) -> Result<Self> {
        Ok(Self {
            panel: Popover::new(compositor, look, true, 3)?,
            searcher: Searcher::default(),
            apps: vec![],
            apps_read: None,
            icons: HashMap::new(),
            recent: vec![],
            clips: vec![],
            ignore_clip: None,
            text: String::new(),
            hits: vec![],
            selected: 0,
            armed: None,
            rows: 0,
        })
    }

    pub fn open(&mut self, gpu: &Gpu, worker: &Worker, look: Look, screen: Rect) -> Result<()> {
        let (w, h) = ((WIDTH * look.scale) as i32, (height(MAX_HITS) * look.scale).ceil() as i32);
        // A quarter down, where the eyes are.
        let rect = Rect { x: screen.x + (screen.w - w) / 2, y: screen.y + screen.h / 5, w, h };
        self.panel.prepare(rect, (w as f32 / 2.0, h as f32 / 3.0), look, look.style.blur.max(9.0))?;
        if self.apps_read.is_none_or(|t| t.elapsed() > APPS_AGE) {
            self.apps_read = Some(Instant::now());
            worker.ask(Job::Apps);
        }
        self.text.clear();
        self.rows = usize::MAX;
        self.search(gpu, worker)?;
        self.panel.show()
    }

    pub fn close(&mut self) -> Result<()> {
        self.icons.clear();
        self.panel.close()
    }

    fn search(&mut self, gpu: &Gpu, worker: &Worker) -> Result<()> {
        self.hits = self.searcher.find(&self.text, &self.apps, &self.recent, &self.clips);
        self.selected = 0;
        self.armed = None;
        for hit in &self.hits {
            if let Hit::App(i) = hit {
                let path = &self.apps[*i].path;
                if !self.icons.contains_key(path) {
                    self.icons.insert(path.clone(), None);
                    worker.ask(Job::Icon(path.clone(), (ICON * self.panel.look.scale) as i32));
                }
            }
        }
        self.repaint(gpu)
    }

    fn lines(&self) -> Vec<Line> {
        let line = |title: &str, detail: &str, g| Line {
            title: title.into(),
            detail: detail.into(),
            picture: Picture::Glyph(g),
        };
        self.hits
            .iter()
            .map(|hit| match hit {
                Hit::Answer(a) => line(a, "Enter to copy", glyph::CALCULATOR),
                Hit::App(i) => Line {
                    title: self.apps[*i].name.clone(),
                    detail: "App".into(),
                    picture: Picture::Icon(self.icons.get(&self.apps[*i].path).cloned().flatten()),
                },
                Hit::Command(c) => {
                    let armed = self.armed == Some(*c);
                    line(command::get(*c).title, if armed { "Press Enter again" } else { "Command" }, glyph::COMMAND)
                }
                Hit::Clip(i) => {
                    let one_line = self.clips[*i].split_whitespace().collect::<Vec<_>>().join(" ");
                    let short: String = one_line.chars().take(120).collect();
                    line(&short, "Enter to copy", glyph::CLIPBOARD)
                }
                Hit::Web(text) => line(&format!("Search the web for \"{text}\""), "Browser", glyph::GLOBE),
            })
            .collect()
    }

    fn repaint(&mut self, gpu: &Gpu) -> Result<()> {
        let lines = self.lines();
        if lines.len() != self.rows {
            self.rows = lines.len();
            let area = Area::new(0.0, 0.0, WIDTH, height(self.rows));
            self.panel.set_glass(gpu, &[(area, 26.0)], 0.5)?;
        }
        let (text, selected) = (self.text.clone(), self.selected);
        self.panel.paint(gpu, |c| paint(c, &text, &lines, selected))
    }

    pub fn receive(&mut self, gpu: &Gpu, worker: &Worker, done: Done) -> Result<()> {
        match done {
            Done::Apps(apps) if !apps.is_empty() => {
                self.apps = apps;
                if self.panel.is_open() {
                    return self.search(gpu, worker);
                }
            }
            Done::Icon(path, icon) if self.panel.is_open() => {
                self.icons.insert(path, icon.map(Rc::new));
                return self.repaint(gpu);
            }
            _ => {}
        }
        Ok(())
    }

    pub fn remember_copy(&mut self) {
        let Some(text) = system::clipboard_text(self.panel.window.id()) else { return };
        if self.ignore_clip.take().as_ref() == Some(&text) {
            return;
        }
        self.clips.retain(|c| *c != text);
        self.clips.insert(0, text);
        self.clips.truncate(MAX_CLIPS);
    }

    pub fn forget_copies(&mut self) {
        self.clips.clear();
    }

    pub fn copy(&mut self, text: &str) {
        self.ignore_clip = Some(text.into());
        system::set_clipboard_text(self.panel.window.id(), text);
    }

    pub fn handle(&mut self, gpu: &Gpu, worker: &Worker, e: Event) -> Result<Option<Choice>> {
        match e {
            Event::Timer(TIMER_HIDE) => self.panel.finish_closing()?,
            _ if !self.panel.is_open() => {}
            Event::Deactivated => self.close()?,
            Event::Text(c) if self.text.len() < 300 => {
                self.text.push(c);
                self.search(gpu, worker)?;
            }
            Event::Key { code, ctrl } => match (code, ctrl) {
                // Escape empties the box first, then closes it.
                (0x1B, _) if self.text.is_empty() => self.close()?,
                (0x1B, _) => {
                    self.text.clear();
                    self.search(gpu, worker)?;
                }
                (0x0D, _) => return self.choose(gpu),
                (0x08, false) => {
                    self.text.pop();
                    self.search(gpu, worker)?;
                }
                (0x08, true) => {
                    let kept = self.text.trim_end().rfind(' ').map_or(0, |i| i + 1);
                    self.text.truncate(kept);
                    self.search(gpu, worker)?;
                }
                // Ctrl+V
                (0x56, true) => {
                    if let Some(t) = system::clipboard_text(self.panel.window.id()) {
                        self.text.extend(t.chars().filter(|c| !c.is_control()).take(200));
                        self.search(gpu, worker)?;
                    }
                }
                // Down and Tab, then up.
                (0x28 | 0x09, _) => self.select(gpu, 1)?,
                (0x26, _) => self.select(gpu, -1)?,
                _ => {}
            },
            Event::PointerMoved { x, y } => {
                let p = self.panel.point(x, y);
                if let Some(i) = (0..self.hits.len()).find(|i| row(*i).contains(p))
                    && i != self.selected
                {
                    self.selected = i;
                    self.armed = None;
                    self.repaint(gpu)?;
                }
            }
            Event::Click { x, y } => {
                let p = self.panel.point(x, y);
                if let Some(i) = (0..self.hits.len()).find(|i| row(*i).contains(p)) {
                    self.selected = i;
                    return self.choose(gpu);
                }
                if p.1 > height(self.rows) {
                    self.close()?;
                }
            }
            _ => {}
        }
        Ok(None)
    }

    fn select(&mut self, gpu: &Gpu, step: i32) -> Result<()> {
        let n = self.hits.len() as i32;
        if n > 0 {
            self.selected = (self.selected as i32 + step).rem_euclid(n) as usize;
            self.armed = None;
            self.repaint(gpu)?;
        }
        Ok(())
    }

    fn choose(&mut self, gpu: &Gpu) -> Result<Option<Choice>> {
        let choice = match self.hits.get(self.selected) {
            None => return Ok(None),
            Some(Hit::Command(c)) if command::get(*c).confirm && self.armed != Some(*c) => {
                self.armed = Some(*c);
                self.repaint(gpu)?;
                return Ok(None);
            }
            Some(Hit::Command(c)) => Choice::Run(*c),
            Some(Hit::Answer(a)) => Choice::Copy(a.clone()),
            Some(Hit::Clip(i)) => Choice::Copy(self.clips[*i].clone()),
            Some(Hit::Web(t)) => Choice::Web(t.clone()),
            Some(Hit::App(i)) => {
                let path = self.apps[*i].path.clone();
                self.recent.retain(|p| *p != path);
                self.recent.insert(0, path.clone());
                self.recent.truncate(MAX_RECENT);
                Choice::Open(path)
            }
        };
        self.close()?;
        Ok(Some(choice))
    }
}
