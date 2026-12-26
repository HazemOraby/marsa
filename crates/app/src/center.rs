//! Control Center: radios, media, quick actions, brightness and volume.
use crate::pages::{Kind, Page, Row, Target};
use crate::popover::{Look, Popover, TIMER_HIDE};
use anyhow::Result;
use marsa_core::command::Command;
use marsa_core::layout::Rect;
use marsa_platform::audio::Speakers;
use marsa_platform::event::Event;
use marsa_platform::system;
use marsa_platform::worker::{Done, Job, MediaKey, Password, Track, Worker};
use marsa_ui::canvas::{Align, Area, Canvas, Ink, WHITE, glyph, white};
use marsa_ui::{Compositor, Gpu};

const GAP: f32 = 12.0;
pub const WIDTH: f32 = 332.0;
pub const HEIGHT: f32 = 64.0 * 4.0 + 74.0 + GAP * 4.0;
const HALF: f32 = (WIDTH - GAP) / 2.0;
const ROUND: f32 = (WIDTH - 3.0 * GAP) / 4.0;
const DARK: Ink = [0.06, 0.08, 0.12, 1.0];

const TIMER_REFRESH: usize = 1;
/// Players do not tell us about the next song, so look while the panel is open.
const REFRESH_MS: u32 = 1_500;

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Part {
    /// The round button switches, the rest of the pill opens the list.
    Wifi,
    Bluetooth,
    WifiList,
    BluetoothList,
    Previous,
    Play,
    Next,
    Media,
    Dark,
    Screenshot,
    Lock,
    Settings,
    Brightness,
    Volume,
}

const ROW2: f32 = 2.0 * (64.0 + GAP);
const ROW3: f32 = ROW2 + ROUND + GAP;
const ROW4: f32 = ROW3 + 64.0 + GAP;

fn round(i: usize) -> Area {
    Area::new(i as f32 * (ROUND + GAP), ROW2, ROUND, ROUND)
}

/// Glass tiles with their corner radius.
const TILES: [(Part, Area, f32); 9] = {
    const fn circle(i: f32) -> Area {
        Area::new(i * (ROUND + GAP), ROW2, ROUND, ROUND)
    }
    [
        (Part::Wifi, Area::new(0.0, 0.0, HALF, 64.0), 32.0),
        (Part::Bluetooth, Area::new(0.0, 64.0 + GAP, HALF, 64.0), 32.0),
        (Part::Media, Area::new(HALF + GAP, 0.0, HALF, 128.0 + GAP), 28.0),
        (Part::Dark, circle(0.0), ROUND / 2.0),
        (Part::Screenshot, circle(1.0), ROUND / 2.0),
        (Part::Lock, circle(2.0), ROUND / 2.0),
        (Part::Settings, circle(3.0), ROUND / 2.0),
        (Part::Brightness, Area::new(0.0, ROW3, WIDTH, 64.0), 26.0),
        (Part::Volume, Area::new(0.0, ROW4, WIDTH, 64.0), 26.0),
    ]
};

fn media_button(part: Part) -> Area {
    let x = HALF
        + GAP
        + HALF / 2.0
        + if part == Part::Previous {
            -46.0
        } else if part == Part::Next {
            46.0
        } else {
            0.0
        };
    Area::new(x - 20.0, 92.0, 40.0, 40.0)
}

/// Track of a slider, inside its tile.
fn track(part: Part) -> Area {
    let y = if part == Part::Brightness { ROW3 } else { ROW4 };
    Area::new(46.0, y + 38.0, WIDTH - 92.0, 6.0)
}

/// Glass areas with their corner radius.
pub fn tiles() -> [(Area, f32); 9] {
    TILES.map(|t| (t.1, t.2))
}

pub fn part_at(p: (f32, f32)) -> Option<Part> {
    let button = [Part::Previous, Part::Play, Part::Next].into_iter().find(|b| media_button(*b).contains(p));
    button.or_else(|| {
        let (part, area, _) = TILES.iter().find(|t| t.1.contains(p))?;
        let on_text = p.0 > area.x + 60.0;
        Some(match part {
            Part::Wifi if on_text => Part::WifiList,
            Part::Bluetooth if on_text => Part::BluetoothList,
            other => *other,
        })
    })
}

/// A point that hits this part, for the tests.
pub fn center_of(part: Part) -> (f32, f32) {
    let tile = |p: Part| TILES.iter().find(|t| t.0 == p).map_or(Area::new(0.0, 0.0, 0.0, 0.0), |t| t.1);
    match part {
        Part::Wifi | Part::Bluetooth => (tile(part).x + 34.0, tile(part).y + 32.0),
        Part::WifiList => (tile(Part::Wifi).x + 100.0, tile(Part::Wifi).y + 32.0),
        Part::BluetoothList => (tile(Part::Bluetooth).x + 100.0, tile(Part::Bluetooth).y + 32.0),
        _ => tile(part).center(),
    }
}

pub fn slider_point(part: Part, value: f32) -> (f32, f32) {
    let t = track(part);
    (t.x + t.w * value, t.y + 3.0)
}

fn slider_value(part: Part, x: f32) -> f32 {
    let t = track(part);
    ((x - t.x) / t.w).clamp(0.0, 1.0)
}

#[derive(Clone, Debug, Default, PartialEq)]
pub struct State {
    /// `None` where the computer has no such radio.
    pub wifi: Option<bool>,
    pub bluetooth: Option<bool>,
    pub network: Option<String>,
    pub track: Option<Track>,
    pub brightness: Option<f32>,
    pub volume: Option<f32>,
    pub dark: bool,
    pub pressed: Option<Part>,
    /// Shown instead of the tiles.
    pub page: Option<Page>,
}

pub fn paint(c: &Canvas, s: &State) {
    if let Some(page) = &s.page {
        return page.paint(c);
    }
    let wifi = match (s.wifi, &s.network) {
        (None, _) => "Not available",
        (Some(false), _) => "Off",
        (_, Some(name)) => name,
        _ => "Not connected",
    };
    pill(c, TILES[0].1, glyph::WIFI, "Wi-Fi", wifi, s.wifi == Some(true), s.pressed == Some(Part::WifiList));
    let bluetooth = match s.bluetooth {
        None => "Not available",
        Some(true) => "On",
        Some(false) => "Off",
    };
    let on = s.bluetooth == Some(true);
    pill(c, TILES[1].1, glyph::BLUETOOTH, "Bluetooth", bluetooth, on, s.pressed == Some(Part::BluetoothList));
    media(c, s);

    for (i, part) in [Part::Dark, Part::Screenshot, Part::Lock, Part::Settings].into_iter().enumerate() {
        let area = round(i);
        let on = part == Part::Dark && s.dark;
        if on || s.pressed == Some(part) {
            c.fill(area, ROUND / 2.0, white(if on { 0.92 } else { 0.25 }));
        }
        let ink = if on { DARK } else { WHITE };
        match part {
            Part::Dark => half_moon(c, area.center(), 11.0, ink),
            Part::Screenshot => c.glyph(area.center(), glyph::SNIP, 24.0, ink),
            Part::Lock => c.glyph(area.center(), glyph::LOCK, 22.0, ink),
            _ => c.glyph(area.center(), glyph::SETTINGS, 23.0, ink),
        }
    }
    slider(c, Part::Brightness, "Display", (glyph::BRIGHTNESS, 13.0), (glyph::BRIGHTNESS, 18.0), s.brightness);
    slider(c, Part::Volume, "Sound", (glyph::MUTE, 14.0), (glyph::VOLUME, 17.0), s.volume);
}

fn pill(c: &Canvas, a: Area, icon: char, title: &str, detail: &str, on: bool, pressed: bool) {
    if pressed {
        c.fill(a, a.h / 2.0, white(0.18));
    }
    let middle = (a.x + 34.0, a.y + a.h / 2.0);
    c.circle(middle, 21.0, white(if on { 0.95 } else { 0.2 }));
    c.glyph(middle, icon, 19.0, if on { DARK } else { WHITE });
    c.glyph((a.x + a.w - 17.0, middle.1), glyph::MORE, 9.0, white(0.6));
    let (x, w) = (a.x + 64.0, a.w - 64.0 - 24.0);
    c.text(Area::new(x, a.y + 13.0, w, 20.0), title, 13.5, true, Align::Left, WHITE);
    c.text(Area::new(x, a.y + 31.0, w, 18.0), detail, 11.5, false, Align::Left, white(0.78));
}

fn media(c: &Canvas, s: &State) {
    let a = TILES[2].1.inset(16.0);
    let (title, artist) = s.track.as_ref().map_or(("Nothing playing", ""), |t| (&t.title, &t.artist));
    let active = s.track.is_some();
    c.text(Area::new(a.x, a.y + 6.0, a.w, 22.0), title, 14.0, true, Align::Left, white(if active { 1.0 } else { 0.8 }));
    c.text(Area::new(a.x, a.y + 28.0, a.w, 18.0), artist, 12.0, false, Align::Left, white(0.75));
    let playing = s.track.as_ref().is_some_and(|t| t.playing);
    for (part, icon, size) in [
        (Part::Previous, glyph::PREVIOUS, 17.0),
        (Part::Play, if playing { glyph::PAUSE } else { glyph::PLAY }, 24.0),
        (Part::Next, glyph::NEXT, 17.0),
    ] {
        let b = media_button(part);
        if s.pressed == Some(part) {
            c.fill(b, 20.0, white(0.22));
        }
        c.glyph(b.center(), icon, size, white(if active { 1.0 } else { 0.4 }));
    }
}

fn half_moon(c: &Canvas, (x, y): (f32, f32), r: f32, ink: Ink) {
    c.outline(Area::new(x - r, y - r, 2.0 * r, 2.0 * r), r, 2.0, ink);
    c.clipped(Area::new(x, y - r, r, 2.0 * r), |c| c.circle((x, y), r, ink));
}

fn slider(c: &Canvas, part: Part, title: &str, low: (char, f32), high: (char, f32), value: Option<f32>) {
    let t = track(part);
    let y = t.y + t.h / 2.0;
    c.text(Area::new(18.0, t.y - 29.0, 200.0, 20.0), title, 13.0, true, Align::Left, WHITE);
    let faint = white(if value.is_some() { 0.9 } else { 0.4 });
    c.glyph((26.0, y), low.0, low.1, faint);
    c.glyph((WIDTH - 26.0, y), high.0, high.1, faint);
    c.fill(t, 3.0, white(0.28));
    let Some(v) = value else {
        let why = Area::new(120.0, t.y - 29.0, WIDTH - 138.0, 20.0);
        c.text(why, "Not available", 11.5, false, Align::Right, white(0.7));
        return;
    };
    c.fill(Area::new(t.x, t.y, (t.w * v).max(t.h), t.h), 3.0, WHITE);
    // A soft edge keeps the knob visible on white pictures.
    c.circle((t.x + t.w * v, y), 10.5, [0.0, 0.0, 0.0, 0.18]);
    c.circle((t.x + t.w * v, y), 9.5, WHITE);
}

fn ask_for_list(worker: &Worker, kind: Kind) {
    worker.ask(if kind == Kind::Wifi { Job::Networks(true) } else { Job::Devices });
}

fn page_result(page: &mut Page, done: &Done) {
    match done {
        Done::Devices(d) => {
            page.nearby.retain(|n| d.iter().all(|p| p.name != n.name));
            page.paired = Some(d.clone());
        }
        Done::Nearby(d) => {
            page.searching = false;
            page.nearby = d.clone();
            if d.is_empty() {
                page.message = Some("Nothing new found. Is it in pairing mode?".into());
            }
        }
        Done::Networks(n) => page.networks = Some(n.clone()),
        Done::Connected(name, worked) if page.busy.as_ref() == Some(name) => {
            page.busy = None;
            page.message = (!worked).then(|| format!("Could not connect to {name}"));
        }
        Done::NeedsPairingPage => system::open("ms-settings:bluetooth", ""),
        _ => {}
    }
    page.scroll_by(0);
}

pub struct Center {
    pub panel: Popover,
    pub state: State,
    speakers: Option<Speakers>,
    dragging: Option<Part>,
}

impl Center {
    pub fn new(compositor: &Compositor, look: Look) -> Result<Self> {
        Ok(Self {
            panel: Popover::new(compositor, look, true, 1)?,
            state: State::default(),
            speakers: None,
            dragging: None,
        })
    }

    /// Opens with its upper right corner at `corner` (screen pixels).
    pub fn open(&mut self, gpu: &Gpu, worker: &Worker, look: Look, corner: (i32, i32)) -> Result<()> {
        let (w, h) = ((WIDTH * look.scale).round() as i32, (HEIGHT * look.scale).round() as i32);
        let rect = Rect { x: corner.0 - w, y: corner.1, w, h };
        self.panel.prepare(rect, (w as f32, 0.0), look, look.style.blur.min(8.0))?;
        self.speakers = Speakers::open().ok();
        self.state.volume = self.speakers.as_ref().map(Speakers::volume);
        self.state.dark = system::is_dark();
        self.state.pressed = None;
        self.state.page = None;
        self.dragging = None;
        // Known values show at once; the slow ones arrive a moment later.
        for job in [Job::Radios, Job::Network, Job::Media, Job::Brightness] {
            worker.ask(job);
        }
        self.set_glass(gpu)?;
        self.repaint(gpu)?;
        self.panel.show()?;
        self.panel.window.set_timer(TIMER_REFRESH, REFRESH_MS);
        Ok(())
    }

    pub fn close(&mut self, worker: &Worker) -> Result<()> {
        if self.panel.is_open() {
            worker.ask(Job::CloseBrightness);
            self.speakers = None;
        }
        self.panel.close()
    }

    fn set_glass(&mut self, gpu: &Gpu) -> Result<()> {
        if self.state.page.is_some() {
            self.panel.set_glass(gpu, &[(Area::new(0.0, 0.0, WIDTH, HEIGHT), 28.0)], 0.45)
        } else {
            self.panel.set_glass(gpu, &tiles(), 0.22)
        }
    }

    pub fn open_page(&mut self, worker: &Worker, kind: Kind) {
        let on = if kind == Kind::Wifi { self.state.wifi } else { self.state.bluetooth };
        self.state.page = Some(Page::new(kind, on));
        if on == Some(true) {
            ask_for_list(worker, kind);
        }
    }

    fn page_event(&mut self, worker: &Worker, e: Event) {
        let Some(page) = &mut self.state.page else { return };
        match e {
            Event::PointerMoved { x, y } => page.hovered = Some(page.target_at(self.panel.point(x, y))),
            Event::PointerLeft => page.hovered = None,
            Event::Wheel { notches, .. } => page.scroll_by(-notches.signum() as i32),
            Event::Text(c) => {
                if let Some((_, typed)) = page.password.as_mut().filter(|p| p.1.chars().count() < 63) {
                    typed.push(c);
                }
            }
            // Backspace
            Event::Key { code: 0x08, .. } => {
                if let Some((_, typed)) = &mut page.password {
                    typed.pop();
                }
            }
            // Ctrl+V
            Event::Key { code: 0x56, ctrl: true } => {
                if let (Some((_, typed)), Some(t)) =
                    (&mut page.password, system::clipboard_text(self.panel.window.id()))
                {
                    typed.extend(t.trim().chars().take(63));
                }
            }
            // Enter
            Event::Key { code: 0x0D, .. } if page.password.is_some() => self.use_target(worker, Target::Connect),
            // Escape goes back one step at a time.
            Event::Key { code: 0x1B, .. } => {
                let target = if page.password.is_some() { Target::Cancel } else { Target::Back };
                self.use_target(worker, target);
            }
            Event::Click { x, y } => {
                let target = page.target_at(self.panel.point(x, y));
                self.use_target(worker, target);
            }
            _ => {}
        }
    }

    fn use_target(&mut self, worker: &Worker, target: Target) {
        let Some(page) = &mut self.state.page else { return };
        match target {
            Target::Back => self.state.page = None,
            Target::Cancel => page.password = None,
            Target::Switch => {
                let Some(on) = page.on else { return };
                (page.on, page.scroll, page.message) = (Some(!on), 0, None);
                let kind = page.kind;
                if kind == Kind::Wifi {
                    self.state.wifi = Some(!on);
                    worker.ask(Job::SetWifi(!on));
                    worker.ask(Job::Network);
                } else {
                    self.state.bluetooth = Some(!on);
                    worker.ask(Job::SetBluetooth(!on));
                }
                if !on {
                    ask_for_list(worker, kind);
                }
            }
            Target::Footer if page.kind == Kind::Wifi => system::open("ms-settings:network-wifi", ""),
            Target::Footer => {
                if page.on == Some(true) && !page.searching {
                    page.searching = true;
                    page.message = None;
                    worker.ask(Job::Nearby);
                }
            }
            Target::Connect if page.can_connect() && page.busy.is_none() => {
                if let Some((network, typed)) = page.password.take() {
                    page.busy = Some(network.name.clone());
                    worker.ask(Job::JoinNetwork(network, Some(Password(typed))));
                }
            }
            Target::Row(i) if page.busy.is_none() => {
                page.message = None;
                match page.rows().get(i) {
                    Some(Row::Device(d)) if !d.paired => {
                        page.busy = Some(d.name.clone());
                        worker.ask(Job::Pair(d.clone()));
                    }
                    Some(Row::Device(d)) if d.audio => {
                        page.busy = Some(d.name.clone());
                        worker.ask(Job::Device(d.clone(), !d.connected));
                    }
                    Some(Row::Device(d)) => {
                        page.message = Some(if d.connected {
                            "Switch the device off to disconnect it".into()
                        } else {
                            "Switch the device on, it connects by itself".into()
                        });
                    }
                    Some(Row::Network(n)) if n.connected => system::open("ms-settings:network-wifi", ""),
                    Some(Row::Network(n)) if n.known || !n.secured => {
                        page.busy = Some(n.name.clone());
                        worker.ask(Job::JoinNetwork(n.clone(), None));
                    }
                    Some(Row::Network(n)) if n.simple => page.password = Some((n.clone(), String::new())),
                    // Company sign-ins need Windows' own dialogs.
                    Some(Row::Network(_)) => system::open("ms-availablenetworks:", ""),
                    Some(Row::AllowLocation) => system::open("ms-settings:privacy-location", ""),
                    _ => {}
                }
            }
            _ => {}
        }
    }

    fn repaint(&mut self, gpu: &Gpu) -> Result<()> {
        let state = self.state.clone();
        self.panel.paint(gpu, |c| paint(c, &state))
    }

    pub fn receive(&mut self, gpu: &Gpu, worker: &Worker, done: &Done) -> Result<()> {
        let before = self.state.clone();
        match done {
            Done::Radios { wifi, bluetooth } => {
                (self.state.wifi, self.state.bluetooth) = (*wifi, *bluetooth);
                if let Some(page) = &mut self.state.page {
                    let now = if page.kind == Kind::Wifi { *wifi } else { *bluetooth };
                    let turned_on = now == Some(true) && page.on != now;
                    page.on = now;
                    if turned_on {
                        ask_for_list(worker, page.kind);
                    }
                }
            }
            Done::Network(n) => self.state.network = n.clone(),
            Done::Media(t) => self.state.track = t.clone(),
            // A value read before the user moved the slider would make it jump back.
            Done::Brightness(b) if self.dragging != Some(Part::Brightness) => self.state.brightness = *b,
            _ => {
                if let Some(page) = &mut self.state.page {
                    page_result(page, done);
                }
            }
        }
        if self.panel.is_open() && self.state != before { self.repaint(gpu) } else { Ok(()) }
    }

    /// Returns a command the rest of the shell has to carry out.
    pub fn handle(&mut self, gpu: &Gpu, worker: &Worker, e: Event) -> Result<Option<Command>> {
        let before = self.state.clone();
        let mut command = None;
        match e {
            Event::Timer(TIMER_HIDE) => {
                self.panel.finish_closing()?;
                return Ok(None);
            }
            _ if !self.panel.is_open() => return Ok(None),
            // Escape or Deactivated close below; everything else belongs to the open page.
            e if self.state.page.is_some() && !matches!(e, Event::Deactivated | Event::Timer(_)) => {
                self.page_event(worker, e);
            }
            Event::Timer(TIMER_REFRESH) => {
                worker.ask(Job::Media);
                if self.dragging.is_none() {
                    self.state.volume = self.speakers.as_ref().map(Speakers::volume);
                }
                self.panel.window.set_timer(TIMER_REFRESH, REFRESH_MS);
            }
            Event::Press { x, y } => {
                let p = self.panel.point(x, y);
                let part = part_at(p);
                self.state.pressed = part.filter(|p| !matches!(p, Part::Media | Part::Brightness | Part::Volume));
                match part {
                    Some(slider @ (Part::Brightness | Part::Volume)) if self.value(slider).is_some() => {
                        self.dragging = Some(slider);
                        self.panel.window.capture_mouse(true);
                        self.slide(worker, slider, slider_value(slider, p.0));
                    }
                    // The gaps between the tiles look like "outside".
                    None => self.close(worker)?,
                    _ => {}
                }
            }
            Event::PointerMoved { x, y } => {
                if let Some(slider) = self.dragging {
                    let value = slider_value(slider, self.panel.point(x, y).0);
                    self.slide(worker, slider, value);
                }
            }
            Event::Click { x, y } => {
                if self.dragging.take().is_some() {
                    self.panel.window.capture_mouse(false);
                } else if let Some(part) = self.state.pressed.take()
                    && part_at(self.panel.point(x, y)) == Some(part)
                {
                    command = self.activate(worker, part)?;
                }
            }
            Event::Wheel { y, notches } => {
                let part = part_at((WIDTH / 2.0, y as f32 / self.panel.look.scale));
                if let Some(slider @ (Part::Brightness | Part::Volume)) = part
                    && let Some(v) = self.value(slider)
                {
                    self.slide(worker, slider, (v + notches * 0.05).clamp(0.0, 1.0));
                }
            }
            Event::PointerLeft if self.dragging.is_none() => self.state.pressed = None,
            // Escape
            Event::Key { code: 0x1B, .. } | Event::Deactivated => self.close(worker)?,
            _ => {}
        }
        if self.panel.is_open() && self.state != before {
            if self.state.page.is_some() != before.page.is_some() {
                self.set_glass(gpu)?;
            }
            self.repaint(gpu)?;
        }
        Ok(command)
    }

    fn value(&self, slider: Part) -> Option<f32> {
        if slider == Part::Volume { self.state.volume } else { self.state.brightness }
    }

    fn slide(&mut self, worker: &Worker, slider: Part, value: f32) {
        if slider == Part::Volume {
            self.state.volume = Some(value);
            self.speakers.iter().for_each(|s| s.set_volume(value));
        } else {
            // A completely dark screen would be hard to undo.
            let value = value.max(0.02);
            self.state.brightness = Some(value);
            worker.ask(Job::SetBrightness(value));
        }
    }

    fn activate(&mut self, worker: &Worker, part: Part) -> Result<Option<Command>> {
        Ok(match part {
            Part::WifiList => {
                self.open_page(worker, Kind::Wifi);
                None
            }
            Part::BluetoothList => {
                self.open_page(worker, Kind::Bluetooth);
                None
            }
            Part::Wifi => {
                if let Some(on) = &mut self.state.wifi {
                    *on = !*on;
                    worker.ask(Job::SetWifi(*on));
                    worker.ask(Job::Network);
                }
                None
            }
            Part::Bluetooth => {
                if let Some(on) = &mut self.state.bluetooth {
                    *on = !*on;
                    let now_on = *on;
                    worker.ask(Job::SetBluetooth(now_on));
                    // Turning it on is only the first step; show what to connect.
                    if now_on {
                        self.open_page(worker, Kind::Bluetooth);
                    }
                }
                None
            }
            Part::Previous => {
                worker.ask(Job::MediaKey(MediaKey::Previous));
                None
            }
            Part::Next => {
                worker.ask(Job::MediaKey(MediaKey::Next));
                None
            }
            Part::Play => {
                if let Some(t) = &mut self.state.track {
                    t.playing = !t.playing;
                }
                worker.ask(Job::MediaKey(MediaKey::PlayPause));
                None
            }
            Part::Dark => {
                self.state.dark = !self.state.dark;
                Some(Command::ToggleDark)
            }
            Part::Screenshot | Part::Lock | Part::Settings => {
                self.close(worker)?;
                Some(match part {
                    Part::Screenshot => Command::Screenshot,
                    Part::Lock => Command::Lock,
                    _ => Command::WindowsSettings,
                })
            }
            Part::Media | Part::Brightness | Part::Volume => None,
        })
    }
}
