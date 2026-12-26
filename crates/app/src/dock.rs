use crate::log;
use anyhow::{Context, Result};
use marsa_config::{
    Behaviour, CursorStyle, Hide, Motion, Store, TaskbarMode, Transparency, Watcher, next_preset, with_preset,
    with_value,
};
use marsa_core::command::Command;
use marsa_core::glass::{self, Glass, Image};
use marsa_core::layout::{Contents, LAUNCH_HOP, Layout, Pose, Rect};
use marsa_core::magnify::scale_at;
use marsa_core::spring::{Spring, SpringParams};
use marsa_core::style::Style;
use marsa_platform::adaptive::Effects;
use marsa_platform::apps::{self, App, Cover, Window};
use marsa_platform::backdrop::Wallpaper;
use marsa_platform::drop::{self, DropKind};
use marsa_platform::event::{self, Event};
use marsa_platform::hooks::WindowHooks;
use marsa_platform::monitor::{Usage, mb};
use marsa_platform::notices::{self, Notice};
use marsa_platform::popup::Reserved;
use marsa_platform::taskbar;
use marsa_platform::window::{DockWindow, InputMode, MonitorArea, Shape, monitors, primary_monitor};
use marsa_platform::{files, thumbs};
use marsa_ui::Vector2;
use marsa_ui::{CompositionDrawingSurface, Compositor, DockScene, Gpu, IconState, dot_size};
use std::collections::HashMap;
use std::path::PathBuf;
use std::rc::Rc;
use std::sync::Arc;
use std::sync::atomic::{AtomicU32, Ordering};
use std::time::Instant;

pub const TIMER_SELF_TEST: usize = 1;
const TIMER_RELOAD: usize = 2;
const TIMER_WINDOWS: usize = 3;
const TIMER_COVER: usize = 4;
/// Editors save in several steps, so read the file a moment after the first of them.
const RELOAD_DELAY_MS: u32 = 30;
const RELOAD_TRIES: u32 = 5;
/// Apps open and close several helper windows at once.
const WINDOWS_DELAY_MS: u32 = 120;
const COVER_DELAY_MS: u32 = 60;
/// The shell keeps icons up to this size; larger requests only blur them.
const ICON_SOURCE: i32 = 256;

const SLIDE: SpringParams = SpringParams { stiffness: 260.0, damping: 30.0, mass: 1.0 };
/// Icons making room for each other.
const ROW: SpringParams = SpringParams { stiffness: 420.0, damping: 41.0, mass: 1.0 };
/// One jump of an icon whose app is starting, and how many there are if no window comes.
const JUMP_SECONDS: f32 = 0.62;
const MOST_JUMPS: f32 = 10.0;
/// An icon while the mouse button is down on it.
const PRESSED: f32 = 0.6;
const BROWSERS: [&str; 6] = ["msedge.exe", "chrome.exe", "firefox.exe", "brave.exe", "opera.exe", "vivaldi.exe"];

#[derive(Clone, Copy, Default)]
pub struct FrameStats {
    pub frames: u64,
    pub worst_ms: f32,
    pub active_seconds: f32,
}

pub enum Settings {
    /// A fixed look that ignores the user's files.
    Fixed(Style),
    /// The config folder, applied again whenever it changes.
    Live(Store),
}

/// A test that runs on the UI thread, one step per timer. Returns false when finished.
pub trait Test {
    fn advance(&mut self, dock: &mut Dock) -> Result<bool>;
}

/// Icons at the end of the dock that are not apps.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Place {
    Downloads,
    Bin,
}

pub struct Item {
    pub app: App,
    pub place: Option<Place>,
    pub pinned: bool,
    /// When the user last looked at this app. Older notifications do not count.
    seen: i64,
    /// A window of it blinked.
    attention: bool,
    /// What its badge says, if there is one.
    pub badge: Option<String>,
    /// Open windows, front to back.
    pub windows: Vec<isize>,
    /// How far it is drawn from its place in the row, on the way there.
    shift: Spring,
    /// 0-1 while a new icon appears.
    grow: Spring,
    /// Seconds since its app was started, and when the jumping ends.
    jump: Option<(f32, f32)>,
}

impl Item {
    fn is_settled(&self) -> bool {
        self.shift.is_settled() && self.grow.is_settled() && self.jump.is_none()
    }

    fn snap(&mut self) {
        self.shift = Spring::at_rest(0.0);
        self.grow = Spring::at_rest(1.0);
        self.jump = None;
    }

    fn step(&mut self, dt: f32) {
        self.shift.step(dt, &ROW);
        self.grow.step(dt, &ROW);
        // Below a tenth of a pixel nothing can be seen any more.
        if self.shift.value.abs() < 0.1 && self.shift.velocity.abs() < 4.0 {
            self.shift.snap();
        }
        if let Some((t, end)) = &mut self.jump {
            *t += dt;
            // Once the window is there, the current jump is the last.
            if !self.windows.is_empty() {
                *end = end.min((*t / JUMP_SECONDS).ceil() * JUMP_SECONDS);
            }
            if *t >= *end {
                self.jump = None;
            }
        }
    }

    /// Height of the current jump, 0-1.
    fn lift(&self) -> f32 {
        let t = self.jump.map_or(0.0, |j| (j.0 / JUMP_SECONDS).fract());
        4.0 * t * (1.0 - t)
    }
}

pub struct Dock {
    // Fields drop in order: the visuals must go before the window that hosts them.
    pub gpu: Rc<Gpu>,
    scene: DockScene,
    icons: HashMap<String, CompositionDrawingSurface>,
    badges: HashMap<String, (CompositionDrawingSurface, Vector2)>,
    /// Who sent the waiting notifications, and when.
    notices: Vec<Notice>,
    bin_full: bool,
    downloads: Option<PathBuf>,
    /// Whether these icons are on rounded squares.
    tiles: bool,
    /// Looking an app up is slow, and windows open and close all the time.
    known: HashMap<String, Option<App>>,
    _watcher: Option<Watcher>,
    /// Present in the real dock, absent in the tests that only need one icon.
    hooks: Option<WindowHooks>,
    /// Room at the lower edge that windows leave free.
    reserved: Reserved,
    pub window: DockWindow,
    pub mode: InputMode,
    pub settings: Settings,
    /// The wallpaper behind the bar, across the whole screen, already softened.
    strip: Option<(Wallpaper, Rect, f32, Image)>,
    lens_of: Option<(Style, Rect, Wallpaper)>,
    /// A right click that the shell should answer with a menu: for this app, or for the
    /// dock itself.
    pub menu: Option<Option<String>>,
    /// The monitor it is on, if not the primary one.
    pub home: Option<isize>,
    pub layout: Layout,
    pub effects: Effects,
    pub items: Vec<Item>,
    pub pose: Pose,
    pointer: Option<i32>,
    /// 0 = all icons at rest, 1 = the wave under the mouse at full height. Only this is
    /// animated: the wave itself follows the mouse without any delay.
    zoom: Spring,
    /// Where icons and the ends of the bar were on the screen, to animate changes.
    places: HashMap<String, f32>,
    ends: [f32; 2],
    end_shift: [Spring; 2],
    /// Last known pointer position; the row stays anchored to it while it shrinks back.
    anchor: f32,
    pub hovered: Option<usize>,
    /// 0 = in place, 1 = below the edge of the screen.
    slide: Spring,
    pub covered: Cover,
    taskbar: TaskbarMode,
    last_frame: Option<Instant>,
    pub stats: FrameStats,
    test: Option<Box<dyn Test>>,
    /// A real mouse would disturb the measurements.
    pub ignore_mouse: bool,
    /// Reads of the config files so far for the current change; `None` when none is due.
    /// A pending read is never postponed, or constant saving would block every update.
    reload_tries: Option<u32>,
    /// An icon held with the left button: its place, where it was grabbed, and whether it
    /// has moved far enough to count as dragging.
    held: Option<(usize, i32, bool)>,
    windows_due: bool,
    cover_due: bool,
    /// How many config changes have been applied.
    pub applied: Arc<AtomicU32>,
    running: bool,
}

impl Dock {
    /// `real` shows the user's apps and manages the taskbar. Otherwise there is one icon on
    /// a wide bar, for measuring.
    pub fn new(compositor: &Compositor, gpu: Rc<Gpu>, mode: InputMode, settings: Settings, real: bool) -> Result<Self> {
        let window = DockWindow::create(mode).context("creating the dock window")?;
        let scene = DockScene::new(compositor, window.visual).context("creating the visual tree")?;
        let watcher = match &settings {
            Settings::Live(store) => {
                log::line(format_args!("watching {}", store.dir().display()));
                store.errors.iter().for_each(|e| log::line(format_args!("config error: {e}")));
                let ui = window.notifier();
                Some(Watcher::new(store.dir(), move || ui.config_changed()).context("watching the config folder")?)
            }
            Settings::Fixed(_) => None,
        };
        let mut dock = Self {
            layout: Layout::new(style_of(&settings), 96, Contents::default()),
            hooks: real.then(|| window.watch_windows()),
            gpu,
            scene,
            icons: HashMap::new(),
            badges: HashMap::new(),
            notices: vec![],
            bin_full: false,
            downloads: if real { files::downloads() } else { None },
            tiles: false,
            known: HashMap::new(),
            _watcher: watcher,
            reserved: Reserved::default(),
            window,
            mode,
            settings,
            strip: None,
            lens_of: None,
            menu: None,
            home: None,
            effects: Effects::read(),
            items: vec![],
            pose: Pose::default(),
            pointer: None,
            anchor: 0.0,
            zoom: Spring::at_rest(0.0),
            places: HashMap::new(),
            ends: [0.0; 2],
            end_shift: [Spring::at_rest(0.0); 2],
            hovered: None,
            slide: Spring::at_rest(0.0),
            covered: Cover::Free,
            taskbar: TaskbarMode::Keep,
            last_frame: None,
            stats: FrameStats::default(),
            test: None,
            ignore_mouse: false,
            reload_tries: None,
            held: None,
            windows_due: false,
            cover_due: false,
            applied: Arc::default(),
            running: true,
        };
        if real {
            dock.import_pins();
            dock.bin_full = files::in_bin() > 0;
            if let Err(e) = dock.window.accept_files() {
                log::line(format_args!("cannot receive dropped files: {e}"));
            }
        }
        dock.update_items()?;
        dock.refresh()?;
        dock.update_cover()?;
        log::line(format_args!("ready with {} icons", dock.items.len()));
        Ok(dock)
    }

    /// The monitor it is on. It goes back to the primary one when its own disappears.
    pub fn area(&self) -> MonitorArea {
        let home = self.home.and_then(|id| monitors().into_iter().find(|m| m.id == id));
        home.unwrap_or_else(primary_monitor)
    }

    pub fn move_to(&mut self, monitor: isize) -> Result<()> {
        self.home = Some(monitor);
        // Icons should not fly across from the other screen.
        self.places.clear();
        self.point_at(None)?;
        self.refresh()?;
        self.update_cover()
    }

    /// One step of the animation, if there is one.
    pub fn draw_if_moving(&mut self) -> Result<()> {
        if self.is_settled() {
            self.last_frame = None;
            return Ok(());
        }
        self.frame()
    }

    fn real(&self) -> bool {
        self.hooks.is_some()
    }

    /// Renders only while something moves. Otherwise the thread sleeps until input.
    pub fn run(&mut self) -> Result<()> {
        while self.running {
            for (window, e) in event::pump() {
                if window == self.window.id() || e == Event::Quit {
                    self.handle(e)?;
                }
            }
            self.rest_or_draw()?;
        }
        Ok(())
    }

    pub fn is_running(&self) -> bool {
        self.running
    }

    /// Draws the next frame of an animation, or sleeps until something happens.
    pub fn rest_or_draw(&mut self) -> Result<()> {
        if !self.running {
            return Ok(());
        }
        if self.is_settled() {
            self.last_frame = None;
            event::wait();
        } else {
            event::wait_for_frame();
            self.frame()?;
        }
        Ok(())
    }

    pub fn handle(&mut self, e: Event) -> Result<()> {
        match e {
            Event::PointerMoved { .. }
            | Event::PointerLeft
            | Event::Press { .. }
            | Event::Click { .. }
            | Event::MiddleClick { .. }
            | Event::ContextMenu { .. }
            | Event::DropOver { .. }
                if self.ignore_mouse => {}
            Event::Press { x, .. } => {
                self.held = self.pose.icon_at(x as f32).map(|i| (i, x, false));
                self.present()?;
            }
            Event::PointerMoved { x, .. } => {
                self.drag_to(x)?;
                self.point_at(Some(x))?;
            }
            Event::PointerLeft => {
                self.drop_icon()?;
                self.point_at(None)?;
            }
            Event::Click { x, .. } => {
                if self.drop_icon()? {
                    return Ok(());
                }
                if let Some(i) = self.pose.icon_at(x as f32) {
                    self.click(i);
                }
                self.present()?;
            }
            Event::MiddleClick { x, .. } => {
                if let Some(i) = self.pose.icon_at(x as f32) {
                    self.launch(i);
                }
            }
            Event::ContextMenu { x, y } => {
                self.held = None;
                // Only the icons themselves: everything between them is the glass.
                let on = |place: &(f32, f32)| {
                    let r = self.layout.icon_rect(*place, 0.0);
                    (r.x..r.x + r.w).contains(&x) && (r.y..r.y + r.h).contains(&y)
                };
                let app = self.pose.icons.iter().position(on).map(|i| self.items[i].app.path.clone());
                self.menu = Some(app);
                self.present()?;
            }
            Event::DropOver { x } => self.point_at(Some(x))?,
            Event::Dropped { x } => self.receive_files(x, drop::take_files()),
            Event::Attention(window) => {
                let front = apps::foreground();
                let item = self.items.iter_mut().find(|i| i.windows.contains(&window));
                if let Some(item) = item.filter(|i| !i.windows.contains(&front)) {
                    let first = !std::mem::replace(&mut item.attention, true);
                    if first && self.animate() {
                        // One jump, like on a Mac.
                        let i = self.items.iter().position(|i| i.windows.contains(&window)).unwrap_or(0);
                        self.items[i].jump = Some((0.0, JUMP_SECONDS));
                    }
                    self.update_badges()?;
                }
            }
            Event::EnvironmentChanged => {
                self.refresh()?;
                self.update_cover()?;
            }
            Event::ConfigChanged => {
                if self.reload_tries.replace(0).is_none() {
                    self.window.set_timer(TIMER_RELOAD, RELOAD_DELAY_MS);
                }
            }
            Event::WindowsChanged => {
                if !std::mem::replace(&mut self.windows_due, true) {
                    self.window.set_timer(TIMER_WINDOWS, WINDOWS_DELAY_MS);
                }
            }
            Event::ActiveMoved => {
                if !std::mem::replace(&mut self.cover_due, true) {
                    self.window.set_timer(TIMER_COVER, COVER_DELAY_MS);
                }
            }
            Event::Timer(TIMER_RELOAD) => self.reload()?,
            // The row must not be rebuilt under the user's hand.
            Event::Timer(TIMER_WINDOWS) if self.is_dragging() => self.window.set_timer(TIMER_WINDOWS, WINDOWS_DELAY_MS),
            Event::Timer(TIMER_WINDOWS) => {
                self.windows_due = false;
                if self.taskbar == TaskbarMode::Hidden {
                    taskbar::hide_again();
                }
                self.hooks.iter().for_each(WindowHooks::follow_active);
                if self.update_items()? {
                    self.refresh()?;
                }
                self.update_cover()?;
            }
            Event::Timer(TIMER_COVER) => {
                self.cover_due = false;
                self.update_cover()?;
            }
            Event::Timer(_) => {
                if let Some(mut test) = self.test.take() {
                    if test.advance(self)? {
                        self.test = Some(test);
                    } else {
                        self.running = false;
                    }
                }
            }
            Event::ExplorerRestarted => {
                // It forgot our reserved space and shows its taskbar again.
                self.reserved.forget();
                taskbar::restore();
                self.taskbar = TaskbarMode::Keep;
                self.refresh()?;
            }
            Event::Quit => self.running = false,
            _ => {}
        }
        Ok(())
    }

    // ---- settings ----

    pub fn style(&self) -> &Style {
        style_of(&self.settings)
    }

    pub fn behaviour(&self) -> Behaviour {
        match &self.settings {
            Settings::Fixed(_) => Behaviour::default(),
            Settings::Live(store) => store.behaviour.clone(),
        }
    }

    pub fn animate(&self) -> bool {
        match self.behaviour().effects.motion {
            Motion::System => self.effects.animations_enabled,
            Motion::Full => true,
            Motion::Reduced => false,
        }
    }

    /// Whether the glass of the current theme may be used. Our own lens keeps working in
    /// battery saver, where Windows turns its blur off.
    pub fn frosted(&self) -> bool {
        let e = &self.effects;
        match self.behaviour().effects.transparency {
            Transparency::System if self.style().lens => e.transparency_enabled && !e.high_contrast,
            Transparency::System => e.frosted(),
            Transparency::On => true,
            Transparency::Off => false,
        }
    }

    fn reload(&mut self) -> Result<()> {
        let Settings::Live(store) = &mut self.settings else { return Ok(()) };
        let before = (store.style, store.behaviour.clone(), store.errors.clone(), store.pins.clone());
        let tries = self.reload_tries.take().unwrap_or(0) + 1;
        if store.reload(tries >= RELOAD_TRIES).is_err() {
            self.reload_tries = Some(tries);
            self.window.set_timer(TIMER_RELOAD, RELOAD_DELAY_MS);
            return Ok(());
        }
        let pins_changed = before.3 != store.pins;
        if !pins_changed && (&before.0, &before.1, &before.2) == (&store.style, &store.behaviour, &store.errors) {
            return Ok(());
        }
        store.errors.iter().for_each(|e| log::line(format_args!("config error: {e}")));
        // Downloads and the Recycle Bin can be switched on and off.
        if pins_changed || before.1.dock != store.behaviour.dock {
            self.update_items()?;
        }
        self.refresh()?;
        self.update_cover()?;
        self.applied.fetch_add(1, Ordering::Release);
        Ok(())
    }

    // ---- apps ----

    fn import_pins(&mut self) {
        if let Settings::Live(store) = &mut self.settings
            && store.pins.is_none()
            && let Err(e) = store.save_pins(apps::suggested_pins())
        {
            log::line(format_args!("could not save the pinned apps: {e}"));
        }
    }

    /// Matches open windows to icons. Returns whether the row of icons itself changed.
    fn update_items(&mut self) -> Result<bool> {
        let mut old: Vec<Item> = std::mem::take(&mut self.items);
        let before: Vec<(String, bool)> = old.iter().map(|i| (i.app.path.clone(), i.pinned)).collect();
        let places: Vec<String> = old.iter().filter(|i| i.place.is_some()).map(|i| i.app.path.clone()).collect();
        // Keeps the animation of icons that stay.
        let mut keep = |app: App, pinned: bool| {
            let found = old.iter().position(|o| o.app.path == app.path);
            let mut item = found.map(|i| old.swap_remove(i)).unwrap_or_else(|| Item {
                app,
                place: None,
                pinned,
                seen: notices::now(),
                attention: false,
                badge: None,
                windows: vec![],
                shift: Spring::at_rest(0.0),
                grow: Spring::at_rest(1.0),
                jump: None,
            });
            item.windows.clear();
            item.pinned = pinned;
            item
        };

        let known = &mut self.known;
        let mut resolve = |path: &str| known.entry(path.into()).or_insert_with(|| App::from_path(path)).clone();

        let real = self.hooks.is_some();
        let mut items: Vec<Item> = vec![];
        if !real {
            let windows = std::env::var("WINDIR").unwrap_or_else(|_| r"C:\Windows".into());
            items.extend(resolve(&format!(r"{windows}\explorer.exe")).map(|a| keep(a, true)));
        } else if let Settings::Live(Store { pins: Some(pins), .. }) = &self.settings {
            for path in pins {
                match resolve(path) {
                    Some(app) => items.push(keep(app, true)),
                    None => log::line(format_args!("pinned app not found: {path}")),
                }
            }
        }
        if real {
            let mut open = apps::open_windows();
            let running: Vec<String> =
                before.iter().filter(|b| !b.1 && !places.contains(&b.0)).map(|b| b.0.clone()).collect();
            // Icons of unpinned apps keep their order instead of following the active window.
            let home = |w: &Window, items: &[Item]| items.iter().position(|i| belongs(w, &i.app));
            for path in running {
                let app = resolve(&path);
                if let Some(mut app) = app {
                    if let Some(kept) = old_id(&open, &app) {
                        app.id = kept;
                    }
                    if open.iter().any(|w| belongs(w, &app) && home(w, &items).is_none()) {
                        items.push(keep(app, false));
                    }
                }
            }
            for w in open.drain(..) {
                let i = home(&w, &items).or_else(|| {
                    items.push(keep(App::from_window(&w.id)?, false));
                    Some(items.len() - 1)
                });
                if let Some(i) = i {
                    items[i].windows.push(w.handle);
                }
            }
        }
        if real {
            let mut add = |path: String, name: &str, place| {
                let app = App { path, name: name.into(), id: Default::default() };
                let mut item = keep(app, false);
                item.place = Some(place);
                items.push(item);
            };
            let wanted = match &self.settings {
                Settings::Live(store) => store.behaviour.dock,
                Settings::Fixed(_) => Default::default(),
            };
            if let Some(dir) = self.downloads.as_ref().filter(|_| wanted.downloads) {
                add(dir.to_string_lossy().into_owned(), "Downloads", Place::Downloads);
            }
            if wanted.recycle_bin {
                add(files::BIN.into(), "Recycle Bin", Place::Bin);
            }
        }
        self.items = items;
        let after = self.items.iter().map(|i| (i.app.path.clone(), i.pinned));
        let changed = !after.eq(before);
        if changed {
            self.held = None;
            self.load_icons()?;
        }
        for (i, item) in self.items.iter().enumerate() {
            self.scene.set_running(i, !item.windows.is_empty())?;
        }
        self.update_badges()?;
        Ok(changed)
    }

    fn contents(&self) -> Contents {
        let pinned = self.items.iter().filter(|i| i.pinned).count();
        let apps = self.items.iter().filter(|i| i.place.is_none()).count();
        let line = |before: usize, all: usize| (before > 0 && before < all).then_some(before);
        Contents {
            icons: self.items.len(),
            separators: [line(pinned, apps), line(apps, self.items.len())],
            min_bar_width: if self.real() { 0.0 } else { 360.0 },
        }
    }

    fn load_icons(&mut self) -> Result<()> {
        let dpi = self.area().dpi;
        let size = Layout::new(self.style(), dpi, self.contents()).icon_max;
        let tiles = self.style().tiles;
        if size != self.layout.icon_max || tiles != self.tiles {
            self.icons.clear();
        }
        self.tiles = tiles;
        self.icons.retain(|path, _| self.items.iter().any(|i| &i.app.path == path));
        let mut row = vec![];
        for item in &self.items {
            let path = &item.app.path;
            if !self.icons.contains_key(path) {
                let surface = if self.tiles {
                    marsa_platform::icon::load_tile(path, ICON_SOURCE)
                } else {
                    marsa_platform::icon::load_trimmed(path, ICON_SOURCE)
                };
                let surface = surface.and_then(|pixels| self.gpu.icon_surface(&pixels, size));
                match surface {
                    Ok(s) => drop(self.icons.insert(path.clone(), s)),
                    Err(e) => log::line(format_args!("no icon for {path}: {e}")),
                }
            }
            row.push(match self.icons.get(path) {
                Some(s) => s.clone(),
                // An empty place is better than a dock that does not start.
                None => self.gpu.dot_surface(size as f32)?,
            });
        }
        let dot = self.gpu.dot_surface(dot_size(dpi as f32 / 96.0))?;
        self.scene.set_icons(&row, &dot)?;
        self.gpu.trim();
        for (i, item) in self.items.iter().enumerate() {
            self.scene.set_running(i, !item.windows.is_empty())?;
        }
        // The new pictures have no badges yet.
        self.items.iter_mut().for_each(|i| i.badge = None);
        self.badges.clear();
        self.update_badges()
    }

    /// Notifications that are waiting right now.
    pub fn set_notices(&mut self, notices: Vec<Notice>) -> Result<()> {
        self.notices = notices;
        self.update_badges()
    }

    pub fn set_bin(&mut self, full: bool) -> Result<()> {
        if full != self.bin_full {
            self.bin_full = full;
            if self.icons.remove(files::BIN).is_some() {
                self.load_icons()?;
                self.present()?;
            }
        }
        Ok(())
    }

    /// Counts what is new for each app since the user last looked at it.
    pub fn update_badges(&mut self) -> Result<()> {
        if !self.real() {
            return Ok(());
        }
        let on = self.behaviour().dock.badges;
        let front = apps::foreground();
        let size = self.layout.icon_max as f32 * 0.42;
        for (i, item) in self.items.iter_mut().enumerate() {
            if item.windows.contains(&front) {
                (item.seen, item.attention) = (notices::now(), false);
            }
            let id = item.app.id.model.as_deref();
            let new = self.notices.iter().filter(|n| id == Some(n.0.as_str()) && n.1 > item.seen).count() as u32;
            // Numbers in a browser's title belong to some web page.
            let browser = item.app.id.exe.as_ref().is_some_and(|e| BROWSERS.iter().any(|b| e.ends_with(b)))
                && !id.is_some_and(|m| m.contains("_crx_"));
            let titles = item.windows.iter().map(|w| notices::count_in(&thumbs::title(*w)));
            let unread = if browser { 0 } else { titles.max().unwrap_or(0) };
            let badge = match new.max(unread) {
                _ if !on => None,
                0 if item.attention => Some("!".to_string()),
                0 => None,
                n if n > 99 => Some("99+".into()),
                n => Some(n.to_string()),
            };
            if badge == item.badge {
                continue;
            }
            if let Some(text) = &badge {
                if !self.badges.contains_key(text) {
                    self.badges.insert(text.clone(), self.gpu.badge_surface(text, size.max(16.0))?);
                }
                self.scene.set_badge(i, self.badges.get(text).map(|b| (&b.0, b.1)))?;
            } else {
                self.scene.set_badge(i, None)?;
            }
            item.badge = badge;
        }
        Ok(())
    }

    /// What dropping files on this icon does.
    fn drop_kind(item: &Item) -> Option<DropKind> {
        // Store apps cannot be started with a file this way.
        let program = item.app.id.exe.as_ref().filter(|e| !e.contains(r"\windowsapps\"));
        match item.place {
            Some(_) => Some(DropKind::Move),
            None => program.map(|_| DropKind::Open),
        }
    }

    fn receive_files(&mut self, x: i32, list: Vec<String>) {
        let Some(item) = self.pose.icon_at(x as f32).and_then(|i| self.items.get(i)) else { return };
        match (item.place, &item.app.id.exe) {
            (Some(Place::Bin), _) => files::recycle(list),
            (Some(Place::Downloads), _) => files::move_to(list, item.app.path.clone().into()),
            (None, Some(program)) => files::open_with(program, &list),
            _ => {}
        }
    }

    /// Opens the app, brings its window forward, minimizes it, or moves to its next window.
    pub fn click(&mut self, i: usize) {
        let Some(item) = self.items.get(i) else { return };
        if item.place == Some(Place::Downloads) {
            self.menu = Some(Some(item.app.path.clone()));
            return;
        }
        let active = apps::foreground();
        match item.windows.as_slice() {
            [] => self.launch(i),
            [only] if *only == active && !apps::is_minimized(active) => apps::minimize(active),
            [.., last] if item.windows.contains(&active) => apps::activate(*last),
            [first, ..] => apps::activate(*first),
        }
    }

    pub fn launch(&mut self, i: usize) {
        let animate = self.animate();
        if let Some(item) = self.items.get_mut(i) {
            item.app.launch();
            if animate && item.windows.is_empty() && item.place.is_none() {
                item.jump = Some((0.0, MOST_JUMPS * JUMP_SECONDS));
            }
        }
    }

    pub fn is_dragging(&self) -> bool {
        self.held.is_some_and(|h| h.2)
    }

    /// Moves a held icon to the place under the mouse. Only pinned apps have an order.
    fn drag_to(&mut self, x: i32) -> Result<()> {
        let Some((from, start, moving)) = self.held else { return Ok(()) };
        let far = (x - start).abs() as f32 > 8.0 * self.layout.scale;
        if !self.real() || !(moving || far) || !self.items.get(from).is_some_and(|i| i.pinned) {
            return Ok(());
        }
        let pinned = self.items.iter().filter(|i| i.pinned).count();
        let distance = |i: &usize| (self.layout.center(*i) - x as f32).abs();
        let to = (0..pinned).min_by(|a, b| distance(a).total_cmp(&distance(b))).unwrap_or(from);
        self.held = Some((to, start, true));
        if to != from {
            let item = self.items.remove(from);
            self.items.insert(to, item);
            self.load_icons()?;
            self.settle_row();
            // The name label belongs to the old order.
            self.hovered = None;
        }
        if to != from || !moving {
            self.scene.raise(to)?;
        }
        Ok(())
    }

    /// Ends dragging and saves the new order. Returns false for an ordinary click.
    fn drop_icon(&mut self) -> Result<bool> {
        let held = self.held.take().filter(|h| h.2);
        let dragged = held.is_some();
        if let Some((i, ..)) = held {
            // It glides from the mouse to its place.
            if self.animate() {
                self.items[i].shift.value = self.anchor - self.layout.center(i);
            }
            self.update_targets()?;
            let order: Vec<String> = self.items.iter().filter(|i| i.pinned).map(|i| i.app.path.clone()).collect();
            if let Settings::Live(store) = &mut self.settings {
                // Pins whose app is missing right now are kept at the end.
                let lost = store.pins.iter().flatten().filter(|p| !order.contains(p)).cloned();
                let pins = order.iter().cloned().chain(lost).collect();
                if let Err(e) = store.save_pins(pins) {
                    log::line(format_args!("could not save the pinned apps: {e}"));
                }
            }
        }
        Ok(dragged)
    }

    pub fn set_pinned(&mut self, i: usize, pinned: bool) -> Result<()> {
        let path = self.items[i].app.path.clone();
        if let Settings::Live(store) = &mut self.settings {
            let mut pins = store.pins.clone().unwrap_or_default();
            pins.retain(|p| *p != path);
            if pinned {
                pins.push(path);
            }
            if let Err(e) = store.save_pins(pins) {
                log::line(format_args!("could not save the pinned apps: {e}"));
            }
        }
        self.update_items()?;
        self.refresh()
    }

    // ---- appearance ----

    /// Applies the theme, the system preferences and the monitor again.
    fn refresh(&mut self) -> Result<()> {
        self.update_taskbar();
        let area = self.area();
        let layout = Layout::new(self.style(), area.dpi, self.contents());
        if layout.icon_max != self.layout.icon_max || self.style().tiles != self.tiles {
            self.load_icons()?;
        }
        self.layout = layout;
        self.effects = Effects::read();
        let error = matches!(&self.settings, Settings::Live(s) if !s.errors.is_empty());
        let screen = area.full;
        let bottom = if self.real() && self.behaviour().dock.hide == Hide::Never {
            // As much room above the bar as below it.
            let below = self.layout.height - self.layout.bar_bottom();
            let h = self.layout.bar.h + 2 * below;
            let keep = self.behaviour().taskbar.mode == TaskbarMode::Keep;
            let space = self.window.reserve(&self.reserved, Rect { y: screen.y + screen.h - h, h, ..screen }, keep);
            space.y + space.h
        } else {
            self.reserved.clear();
            area.work.y + area.work.h
        };
        let before = self.window.origin().0;
        self.window.place(&self.layout, screen, bottom)?;
        // The mouse stays where it is while the window moves under it.
        let moved = before - self.window.origin().0;
        self.pointer = self.pointer.map(|x| x + moved);
        self.settle_row();
        if let Err(e) = self.update_lens(screen) {
            log::line(format_args!("no lens glass: {e:#}"));
        }
        if let Err(e) = self.scene.apply_style(&self.layout, self.style(), self.frosted(), error) {
            // The dock is still usable without an effect.
            log::line(format_args!("part of the theme is unavailable: {e}"));
        }
        self.point_at(self.pointer)?;
        self.present()
    }

    /// Bends the wallpaper behind the bar, if the theme wants that and something changed.
    fn update_lens(&mut self, screen: Rect) -> Result<()> {
        let style = *self.style();
        if !style.lens || !self.frosted() {
            self.strip = None;
            if self.lens_of.take().is_some() {
                self.scene.set_lens(&self.gpu, None)?;
            }
            return Ok(());
        }
        let (l, k) = (self.layout, self.layout.scale);
        let (x, y) = self.window.origin();
        let bar = Rect { x: x - screen.x, y: y - screen.y + l.bar.y, w: l.width, h: l.bar.h };
        let wallpaper = Wallpaper::current();
        if self.lens_of.as_ref().is_some_and(|o| o.0 == style && o.1 == bar && o.2 == wallpaper) {
            return Ok(());
        }
        let wide = Rect { x: 0, w: screen.w, ..bar };
        let fits = |s: &(Wallpaper, Rect, f32, Image)| s.0 == wallpaper && s.1 == wide && s.2 == style.blur * k;
        if !self.strip.as_ref().is_some_and(fits) {
            let mut image = wallpaper.part((screen.w, screen.h), wide);
            image.blur(style.blur * k);
            self.strip = Some((wallpaper.clone(), wide, style.blur * k, image));
        }
        if let Some((.., behind)) = &self.strip {
            let glass = Glass {
                tint: style.tint,
                tint_opacity: style.tint_opacity,
                saturation: style.saturation,
                bezel: 13.0 * k,
                refraction: 1.0,
                // The rim is drawn separately, because it moves with the bar.
                shine: 0.0,
                rim: 1.0,
            };
            // Longer than the picture: the bar's ends move, so only top and bottom bend.
            let rect = Rect { x: -500, y: 0, w: bar.w + 1000, h: bar.h };
            let shape = glass::Shape { rect, radius: 0.0 };
            let image = glass::render(behind, (bar.x, 0), bar.w, bar.h, &[shape], &glass);
            self.scene.set_lens(&self.gpu, Some(&image))?;
        }
        self.lens_of = Some((style, bar, wallpaper));
        Ok(())
    }

    /// After the row changed: icons start where they were and glide to their new places, and
    /// new ones grow out of nothing.
    fn settle_row(&mut self) {
        let origin = self.window.origin().0 as f32;
        let l = self.layout;
        let moves = self.real() && !self.places.is_empty() && self.animate();
        let old = std::mem::take(&mut self.places);
        for (i, item) in self.items.iter_mut().enumerate() {
            let place = origin + l.center(i);
            if moves {
                match old.get(&item.app.path) {
                    Some(before) => item.shift.value += before - place,
                    None => item.grow.value = 0.0,
                }
            }
            self.places.insert(item.app.path.clone(), place);
        }
        let ends = [origin + l.bar.x as f32, origin + (l.bar.x + l.bar.w) as f32];
        for ((shift, before), now) in self.end_shift.iter_mut().zip(self.ends).zip(ends) {
            if moves {
                shift.value += before - now;
            }
        }
        self.ends = ends;
    }

    fn update_taskbar(&mut self) {
        let mode = self.behaviour().taskbar.mode;
        let Settings::Live(store) = &self.settings else { return };
        if !self.real() || mode == self.taskbar {
            return;
        }
        self.taskbar = mode;
        match mode {
            TaskbarMode::Keep => taskbar::restore(),
            _ => taskbar::hide(store.dir().join("taskbar-before-dock"), mode == TaskbarMode::Hidden),
        }
    }

    fn update_cover(&mut self) -> Result<()> {
        if !self.real() {
            return Ok(());
        }
        let (x, y) = self.window.origin();
        self.covered = match (apps::cover(self.layout.bar.offset(x, y)), self.behaviour().dock.hide) {
            (Cover::Window, Hide::Never) => Cover::Free,
            (cover, _) => cover,
        };
        self.update_targets()
    }

    pub fn is_hidden(&self) -> bool {
        self.slide.target == 1.0
    }

    pub fn point_at(&mut self, x: Option<i32>) -> Result<()> {
        self.pointer = x;
        if let Some(x) = x {
            self.anchor = x as f32;
        }
        self.update_targets()
    }

    fn update_targets(&mut self) -> Result<()> {
        let hide = match self.covered {
            Cover::Free => false,
            Cover::Window => self.pointer.is_none(),
            Cover::Fullscreen => true,
        };
        self.slide.target = if hide { 1.0 } else { 0.0 };
        let wave = self.pointer.is_some() && !self.is_dragging();
        self.zoom.target = if wave { 1.0 } else { 0.0 };
        if !self.animate() {
            self.slide.snap();
            self.zoom.snap();
            self.end_shift = [Spring::at_rest(0.0); 2];
            self.items.iter_mut().for_each(Item::snap);
        }
        self.present()
    }

    /// Ends all movement at once, for the tests.
    pub fn settle_now(&mut self) -> Result<()> {
        self.zoom.snap();
        self.end_shift = [Spring::at_rest(0.0); 2];
        self.items.iter_mut().for_each(Item::snap);
        self.present()
    }

    fn is_settled(&self) -> bool {
        self.slide.is_settled()
            && self.zoom.is_settled()
            && self.end_shift.iter().all(Spring::is_settled)
            && self.items.iter().all(Item::is_settled)
    }

    fn frame(&mut self) -> Result<()> {
        let now = Instant::now();
        // The first frame after a rest has no predecessor to measure against.
        let measured = self.last_frame.replace(now).map(|t| (now - t).as_secs_f32());
        let dt = measured.unwrap_or(1.0 / 120.0);
        let params = self.style().spring;
        self.slide.step(dt, &SLIDE);
        self.zoom.step(dt, &params);
        self.items.iter_mut().for_each(|i| i.step(dt));
        for end in &mut self.end_shift {
            end.step(dt, &ROW);
            if end.value.abs() < 0.1 && end.velocity.abs() < 4.0 {
                end.snap();
            }
        }
        if let Some(dt) = measured {
            self.stats.frames += 1;
            self.stats.active_seconds += dt;
            self.stats.worst_ms = self.stats.worst_ms.max(dt * 1000.0);
        }
        self.present()
    }

    fn present(&mut self) -> Result<()> {
        let l = self.layout;
        let most = 1.0 + (self.style().magnification - 1.0) * self.zoom.value.max(0.0);
        let scale = |i| scale_at(self.anchor - l.center(i), l.influence_radius, most);
        let scales: Vec<f32> = (0..self.items.len()).map(scale).collect();
        self.pose = l.pose(&scales, self.anchor);
        self.pose.icons.iter_mut().zip(&self.items).for_each(|(place, item)| place.0 += item.shift.value);
        self.pose.bar_left += self.end_shift[0].value;
        self.pose.bar_right += self.end_shift[1].value;
        if let Some((i, _, true)) = self.held {
            self.pose.icons[i].0 = self.anchor;
        }
        let state = |(i, item): (usize, &Item)| IconState {
            lift: item.lift() * LAUNCH_HOP * l.scale,
            opacity: item.grow.value.clamp(0.0, 1.0) * if self.held.is_some_and(|h| h.0 == i) { PRESSED } else { 1.0 },
            size: item.grow.value.max(0.0),
        };
        let states: Vec<IconState> = self.items.iter().enumerate().map(state).collect();

        let hovered =
            self.pointer.filter(|_| !self.is_hidden() && !self.is_dragging()).and_then(|x| self.pose.icon_at(x as f32));
        if hovered != self.hovered {
            self.hovered = hovered;
            match hovered.map(|i| self.gpu.label_surface(&self.items[i].app.name, l.scale)) {
                Some(Ok((surface, size))) => self.scene.set_label(Some((&surface, size)))?,
                Some(Err(e)) => log::line(format_args!("could not draw a name: {e}")),
                None => self.scene.set_label(None)?,
            }
        }

        let distance = (l.height - l.bar.y) as f32 + LAUNCH_HOP * l.scale;
        self.scene.apply_pose(&l, &self.pose, &states, self.slide.value * distance, hovered)?;
        self.window.set_shape(self.shape());
        let zone = |((center, size), item): (&(f32, f32), &Item)| {
            let (half, middle) = (size / 2.0, *center);
            Some(((middle - half) as i32, (middle + half) as i32, Self::drop_kind(item)?))
        };
        drop::set_zones(self.pose.icons.iter().zip(&self.items).filter_map(zone).collect());
        Ok(())
    }

    fn shape(&self) -> Shape {
        let l = &self.layout;
        let (left, right) = (self.pose.bar_left.round() as i32, self.pose.bar_right.round() as i32);
        // Down to the screen edge, so a quick flick of the mouse to the bottom still hits.
        let below = |top: i32| Rect { x: left, y: top, w: right - left, h: l.height - top };
        let nothing = Rect { x: 0, y: 0, w: -1, h: -1 };
        if self.is_hidden() {
            let edge = l.height - (3.0 * l.scale).round() as i32;
            let others = if self.covered == Cover::Fullscreen { vec![] } else { vec![below(edge)] };
            return Shape { bar: nothing, corner_radius: 0, others };
        }
        let mut others: Vec<Rect> = self.pose.icons.iter().map(|i| l.icon_rect(*i, 0.0)).collect();
        if self.real() {
            others.push(below(l.bar_bottom()));
        }
        Shape { bar: Rect { x: left, w: right - left, ..l.bar }, corner_radius: l.corner_radius as i32, others }
    }

    // ---- commands ----

    /// Small print for the dock's own menu.
    pub fn notes(&self) -> Vec<String> {
        let u = Usage::read();
        let mut notes = vec![format!("RAM {:.1} MB, CPU time {:.1} s", mb(u.private_working_set), u.cpu_seconds)];
        if self.effects.battery_saver && !self.style().lens {
            notes.push("Energy saver turned the glass off".into());
        }
        if let Settings::Live(store) = &self.settings {
            notes.extend(store.errors.iter().map(|e| format!("Fix {e}")));
        }
        notes
    }

    /// Changes one line of config.toml. The watcher then applies it like any other change.
    pub fn set_value(&self, section: &str, key: &str, value: &str) {
        self.edit("config.toml", |text| with_value(text, section, key, value));
    }

    pub fn edit(&self, file: &str, change: impl FnOnce(&str) -> String) {
        let Settings::Live(store) = &self.settings else { return };
        let path = store.dir().join(file);
        if let Err(e) = std::fs::read_to_string(&path).and_then(|text| std::fs::write(&path, change(&text))) {
            log::line(format_args!("could not change {file}: {e}"));
        }
    }

    pub fn config_dir(&self) -> Option<PathBuf> {
        if let Settings::Live(store) = &self.settings { Some(store.dir().to_path_buf()) } else { None }
    }

    /// Carries out the commands that concern the dock's own files.
    pub fn execute(&mut self, command: Command) {
        let Settings::Live(store) = &self.settings else { return };
        let path = match command {
            Command::Quit => {
                self.running = false;
                return;
            }
            Command::ToggleCursor => {
                let style =
                    if store.behaviour.cursor.style == CursorStyle::Cyber { "\"windows\"" } else { "\"cyber\"" };
                return self.set_value("cursor", "style", style);
            }
            Command::SettingsEdit => store.dir().join("config.toml"),
            Command::ThemeNext | Command::ThemeEdit => store.theme_path(),
            _ => return,
        };
        if command == Command::ThemeNext {
            // Only edits the file. The watcher then applies it like any other change.
            let switched = std::fs::read_to_string(&path)
                .and_then(|text| std::fs::write(&path, with_preset(&text, next_preset(&text))));
            if let Err(e) = switched {
                log::line(format_args!("could not switch theme: {e}"));
            }
        } else {
            marsa_platform::probe::edit_file(&path.to_string_lossy());
        }
    }

    pub fn start_test(&mut self, test: impl Test + 'static) {
        self.ignore_mouse = true;
        self.test = Some(Box::new(test));
    }
}

/// Web apps run inside a browser's program but are apps of their own.
fn belongs(w: &Window, app: &App) -> bool {
    let web_app = w.id.model.as_ref().is_some_and(|m| m.contains("_crx_"));
    w.id.same_model(&app.id) || (!web_app && w.id.same_exe(&app.id))
}

/// The identity of an unpinned app as its window reports it.
fn old_id(open: &[Window], app: &App) -> Option<marsa_platform::apps::AppId> {
    open.iter().find(|w| belongs(w, app)).map(|w| w.id.clone())
}

fn style_of(settings: &Settings) -> &Style {
    match settings {
        Settings::Fixed(style) => style,
        Settings::Live(store) => &store.style,
    }
}
