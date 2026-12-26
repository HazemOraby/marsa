//! Ties the modules together. They never talk to each other: they report commands, and
//! this is where commands are carried out.
use crate::center::Center;
use crate::dock::{Dock, Place, Settings};
use crate::edges::{Edges, Push};
use crate::finder::{Choice, Finder};
use crate::island::Island;
use crate::log;
use crate::menu::{self, Action, AppFacts, Menu, Row};
use crate::mission::Mission;
use crate::popover::{Accent, Look};
use crate::rename::Rename;
use crate::settings::{self, Change};
use crate::sides::{self, Clicked, Colors, Sides};
use crate::switcher::{SHOW_AFTER_MS, Switcher, TIMER_SHOW};
use crate::topbar::TopBar;
use anyhow::{Context, Result};
use marsa_config::{CursorStyle, Hide, Store, current_preset, quoted, with_preset, with_value, without_value};
use marsa_core::command::{self, Command};
use marsa_core::layout::Rect;
use marsa_core::zones::{self, Side, Zone};
use marsa_platform::apps::{self, AppId};
use marsa_platform::audio::VolumeWatch;
use marsa_platform::backdrop::Wallpaper;
use marsa_platform::event::{self, Event, SwitchKey};
use marsa_platform::keyhook::{self, KeyHook};
use marsa_platform::popup::register_hotkey;
use marsa_platform::window::{InputMode, MonitorArea, monitor_at_mouse, monitor_of, monitors, mouse_position};
use marsa_platform::worker::{Done, Job, Worker};
use marsa_platform::{cursor, files, system, thumbs, tile};
use marsa_ui::{Compositor, Gpu};
use std::collections::HashMap;
use std::rc::Rc;
use std::time::Instant;

const HOTKEY_SEARCH: i32 = 1;
pub const TIMER_TEST: usize = 200;
const TIMER_PREVIEW_OPEN: usize = 2;
const TIMER_PREVIEW_CLOSE: usize = 3;
/// Keeps the numbers beside the dock and on its icons fresh.
const TIMER_TICK: usize = 201;
const TICK_MS: u32 = 2_000;
/// Messages and the Recycle Bin are looked at every few ticks.
const SLOW_TICKS: u32 = 3;
const TIMER_MENU: usize = 1;
/// How long a menu waits for the list of recent files.
const MENU_WAIT_MS: u32 = 180;
const PREVIEW_OPEN_MS: u32 = 420;
/// Long enough to move the mouse from the dock up to the previews.
const PREVIEW_CLOSE_MS: u32 = 380;

/// One step of a test. Returns the wait before the next one, or `None` at the end.
pub type Script = Box<dyn FnMut(&mut Shell) -> Result<Option<u32>>>;

/// Why the shell stopped.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum End {
    Quit,
    /// The graphics device is gone; start again with a new one.
    GraphicsLost,
}

/// A window that we put somewhere.
#[derive(Clone, Copy)]
struct Tiled {
    zone: Zone,
    target: Rect,
    /// Where the user had it before.
    original: Rect,
    since: Instant,
}

pub struct Shell {
    pub worker: Worker,
    pub center: Center,
    pub finder: Finder,
    /// One for each monitor, the primary one first.
    pub topbars: Vec<(isize, TopBar)>,
    pub menu: Menu,
    /// App whose menu opens as soon as its recent files are known.
    menu_for: Option<String>,
    pub mission: Mission,
    pub edges: Edges,
    pub sides: Sides,
    pub rename: Rename,
    pub settings: settings::Settings,
    ticks: u32,
    pointer_known: bool,
    /// Whether notifications may be counted, once that is known.
    pub notices_allowed: Option<bool>,
    tiled: HashMap<isize, Tiled>,
    pub end: Option<End>,
    pub switcher: Switcher,
    pub island: Option<Island>,
    pub hook: Option<KeyHook>,
    volume: Option<VolumeWatch>,
    /// Alt+Tab was pressed, but nothing shows yet.
    switching: bool,
    switch_started: Option<Instant>,
    pub switch_took_ms: Option<u128>,
    /// App whose previews open next or are open.
    preview: Option<String>,
    preview_closing: bool,
    pub dock: Dock,
    pub gpu: Rc<Gpu>,
    compositor: Compositor,
    hotkey: String,
    pub hotkey_works: bool,
    /// Whether it is bright at the top and at the bottom.
    wallpaper: Option<(Wallpaper, bool, bool)>,
    active: Option<(AppId, String)>,
    pub script: Option<Script>,
}

impl Shell {
    pub fn new(mode: InputMode, software: bool, store: Store) -> Result<Self> {
        let compositor = Compositor::new().context("starting the compositor")?;
        let gpu = Rc::new(Gpu::new(&compositor, software).context("creating the graphics device")?);
        log::line(format_args!("graphics ready: {}", gpu.adapter));
        let dock = Dock::new(&compositor, gpu.clone(), mode, Settings::Live(store), true)?;
        let look = look(&dock, dock.area().dpi);
        let menu = Menu::new(&compositor, look)?;
        let mission = Mission::new(&compositor, look)?;
        let sides = Sides::new(&compositor)?;
        let rename = Rename::new(&compositor, look)?;
        let settings = settings::Settings::new(&compositor, look)?;
        let center = Center::new(&compositor, look)?;
        let finder = Finder::new(&compositor, look)?;
        finder.panel.window.watch_clipboard();
        if let Err(e) = gpu.watch(finder.panel.window.notifier()) {
            log::line(format_args!("cannot watch the graphics device: {e}"));
        }
        let switcher = Switcher::new(&compositor, look)?;
        let worker = Worker::start(finder.panel.window.notifier());
        worker.ask(Job::Network);
        worker.ask(Job::Apps);
        let mut shell = Self {
            worker,
            center,
            finder,
            topbars: vec![],
            menu,
            menu_for: None,
            mission,
            edges: Edges::default(),
            sides,
            rename,
            settings,
            ticks: 0,
            pointer_known: true,
            notices_allowed: None,
            tiled: HashMap::new(),
            end: None,
            switcher,
            island: None,
            hook: None,
            volume: None,
            switching: false,
            switch_started: None,
            switch_took_ms: None,
            preview: None,
            preview_closing: false,
            dock,
            gpu,
            compositor,
            hotkey: String::new(),
            hotkey_works: false,
            wallpaper: None,
            active: None,
            script: None,
        };
        shell.apply_settings()?;
        shell.update_active()?;
        shell.finder.panel.window.set_timer(TIMER_TICK, 700);
        shell.gpu.trim();
        Ok(shell)
    }

    pub fn run(&mut self) -> Result<End> {
        loop {
            match self.turn() {
                // Drawing fails in every possible way once the graphics device is gone.
                Err(e) if self.gpu.is_lost() => {
                    log::line(format_args!("graphics lost: {e:#}"));
                    return Ok(End::GraphicsLost);
                }
                Err(e) => return Err(e),
                Ok(()) => {}
            }
            if let Some(end) = self.end {
                return Ok(end);
            }
            if !self.dock.is_running() {
                return Ok(End::Quit);
            }
        }
    }

    fn turn(&mut self) -> Result<()> {
        for (window, e) in event::pump() {
            self.route(window, e)?;
        }
        if let Some(wanted) = self.dock.menu.take() {
            self.prepare_menu(wanted)?;
        }
        if self.end.is_some() {
            return Ok(());
        }
        if self.mission.is_moving() {
            event::wait_for_frame();
            self.mission.frame(&self.gpu)?;
            self.dock.draw_if_moving()
        } else {
            self.dock.rest_or_draw()
        }
    }

    pub fn route(&mut self, window: isize, e: Event) -> Result<()> {
        if e == Event::Quit {
            return self.dock.handle(e);
        }
        // A panel that was closed and opened again at once still hears of the closing.
        if e == Event::Deactivated && apps::foreground() == window {
            return Ok(());
        }
        if window == self.dock.window.id() {
            let applied = self.dock.applied.load(std::sync::atomic::Ordering::Relaxed);
            self.dock.handle(e)?;
            match e {
                Event::Press { .. } | Event::Click { .. } | Event::MiddleClick { .. } => {
                    self.close_preview()?;
                    self.menu.panel.close()?;
                }
                Event::PointerMoved { .. } | Event::PointerLeft => self.update_preview()?,
                Event::EnvironmentChanged => self.apply_settings()?,
                Event::ExplorerRestarted => {
                    self.topbars.iter().for_each(|b| b.1.explorer_restarted());
                    self.apply_settings()?;
                }
                Event::WindowsChanged | Event::ActiveMoved | Event::Timer(_) => {
                    if self.dock.applied.load(std::sync::atomic::Ordering::Relaxed) != applied {
                        self.apply_settings()?;
                    }
                    self.update_active()?;
                    if self.switcher.panel.is_open() {
                        let open: Vec<isize> = self.dock.items.iter().flat_map(|i| &i.windows).copied().collect();
                        self.switcher.keep_only(&self.gpu, &open)?;
                    }
                }
                _ => {}
            }
        } else if window == self.center.panel.window.id() {
            if let Some(command) = self.center.handle(&self.gpu, &self.worker, e)? {
                self.execute(command)?;
            }
        } else if window == self.finder.panel.window.id() {
            match e {
                Event::WorkDone => self.receive()?,
                Event::Switch(key) => {
                    self.switch(key)?;
                    keyhook::acknowledge();
                }
                Event::Snap(side) => {
                    self.snap(side)?;
                    keyhook::acknowledge();
                }
                Event::Overview => {
                    self.execute(Command::Overview)?;
                    keyhook::acknowledge();
                }
                Event::GraphicsLost => {
                    log::line(format_args!("the graphics driver restarted"));
                    self.end = Some(End::GraphicsLost);
                }
                Event::VolumeChanged => {
                    if let (Some(island), Some(v)) = (&mut self.island, &self.volume)
                        && !self.center.panel.is_open()
                    {
                        island.show_volume(&self.gpu, v.speakers.volume())?;
                    }
                }
                Event::MediaChanged => self.worker.ask(Job::Media),
                Event::Timer(TIMER_TICK) => self.tick()?,
                Event::Hotkey(HOTKEY_SEARCH) => self.execute(Command::Search)?,
                Event::ClipboardChanged if self.dock.behaviour().search.clipboard_history => {
                    self.finder.remember_copy();
                }
                Event::Timer(TIMER_TEST) => {
                    if let Some(mut script) = self.script.take() {
                        match script(self)? {
                            Some(ms) => {
                                self.script = Some(script);
                                self.finder.panel.window.set_timer(TIMER_TEST, ms);
                            }
                            None => self.dock.execute(Command::Quit),
                        }
                    }
                }
                e => match self.finder.handle(&self.gpu, &self.worker, e)? {
                    Some(Choice::Open(path)) => system::open(&path, ""),
                    Some(Choice::Run(command)) => self.execute(command)?,
                    Some(Choice::Copy(text)) => self.finder.copy(&text),
                    Some(Choice::Web(text)) => {
                        system::open(&format!("{}{}", self.dock.behaviour().search.web, encode(&text)), "");
                    }
                    None => {}
                },
            }
        } else if window == self.menu.panel.window.id() {
            if e == Event::Timer(TIMER_MENU) {
                if let Some(path) = self.menu_for.take() {
                    self.open_menu(Some(path), vec![])?;
                }
            } else if let Some(action) = self.menu.handle(&self.gpu, e)? {
                self.act(action)?;
            }
        } else if self.mission.is_for(window) {
            self.mission.handle(&self.gpu, e)?;
        } else if self.sides.is_for(window) {
            match self.sides.handle(window, e) {
                Some(Clicked::Numbers) => files::open_task_manager(),
                Some(Clicked::Signature) => self.execute(Command::Signature)?,
                None => {}
            }
        } else if window == self.settings.panel.window.id() {
            let facts = self.facts();
            if let Some(change) = self.settings.handle(&self.gpu, e, &facts)? {
                self.change(change)?;
            }
        } else if window == self.rename.panel.window.id() {
            if let Some(name) = self.rename.handle(&self.gpu, e)? {
                let name = if name.is_empty() { "auto" } else { &name };
                self.dock.set_value("sides", "signature", &quoted(name));
            }
        } else if self.edges.is_for(window) {
            match self.edges.handle(window, e) {
                Some(Push::Command(command)) => self.execute(command)?,
                Some(Push::Dock(monitor)) => {
                    self.dock.move_to(monitor)?;
                    self.apply_settings()?;
                }
                None => {}
            }
        } else if self.switcher.is_for(window) {
            match e {
                Event::Timer(TIMER_SHOW) if self.switching => {
                    self.switcher.show()?;
                    let ms = self.switch_started.map_or(0, |t| t.elapsed().as_millis());
                    self.switch_took_ms = Some(ms);
                    if ms > 250 {
                        log::line(format_args!("Alt+Tab took {ms} ms to show"));
                    }
                }
                Event::Timer(TIMER_PREVIEW_OPEN) => self.open_preview()?,
                Event::Timer(TIMER_PREVIEW_CLOSE) if self.preview_closing => self.close_preview()?,
                Event::PointerLeft if self.switcher.over_dock => self.close_preview_soon(),
                e => {
                    if matches!(e, Event::PointerMoved { .. }) {
                        self.preview_closing = false;
                    }
                    self.switcher.handle(&self.gpu, e)?;
                    if matches!(e, Event::Click { .. } | Event::MiddleClick { .. }) && !self.switcher.panel.is_open() {
                        (self.switching, self.preview) = (false, None);
                    }
                }
            }
        } else if let Some(island) = self.island.as_mut().filter(|i| i.window.id() == window) {
            island.handle(&self.gpu, &self.worker, e)?;
        } else if let Some(bar) = self.topbars.iter_mut().map(|b| &mut b.1).find(|b| b.window.id() == window) {
            if let Event::Timer(_) = e {
                self.worker.ask(Job::Network);
                // The default speakers may have changed, for example to headphones.
                if self.volume.is_some() {
                    self.volume = VolumeWatch::start(self.finder.panel.window.notifier()).ok();
                }
            }
            if let Some(command) = bar.handle(&self.gpu, e)? {
                self.execute(command)?;
            }
        }
        Ok(())
    }

    fn receive(&mut self) -> Result<()> {
        let mut icons = false;
        for done in self.worker.finished() {
            if let Done::Network(name) = &done {
                for (_, bar) in &mut self.topbars {
                    bar.state.online = name.is_some();
                    bar.repaint(&self.gpu)?;
                }
            }
            if let Done::Recent(path, files) = &done
                && self.menu_for.as_ref() == Some(path)
            {
                self.menu_for = None;
                self.open_menu(Some(path.clone()), files.clone())?;
            }
            match &done {
                Done::Notices(list) => {
                    self.notices_allowed = Some(list.is_some());
                    self.dock.set_notices(list.clone().unwrap_or_default())?;
                }
                Done::Bin(things) => self.dock.set_bin(*things > 0)?,
                _ => {}
            }
            self.mission.receive(&self.gpu, &done)?;
            if let (Done::Media(track), Some(island)) = (&done, &mut self.island) {
                island.set_track(&self.gpu, track.clone())?;
            }
            icons |= self.switcher.receive(&done);
            self.center.receive(&self.gpu, &self.worker, &done)?;
            self.finder.receive(&self.gpu, &self.worker, done)?;
        }
        // Once for all icons that arrived together.
        if icons {
            self.switcher.repaint(&self.gpu)?;
        }
        Ok(())
    }

    pub fn execute(&mut self, command: Command) -> Result<()> {
        let screen = monitor_at_mouse();
        let look = look(&self.dock, screen.dpi);
        match command {
            Command::Overview if self.mission.is_open() => self.mission.close(None)?,
            Command::Overview => {
                self.close_preview()?;
                self.center.close(&self.worker)?;
                self.finder.close()?;
                self.menu.panel.close()?;
                let windows = self.all_windows();
                self.mission.open(&self.gpu, &self.worker, look, screen, windows)?;
                // The dock and the top bar stay usable, like on a Mac.
                self.topbars.iter().filter(|b| b.1.window.is_visible()).for_each(|b| b.1.window.raise());
                self.dock.window.raise();
                self.edges.raise();
            }
            Command::ControlCenter if self.center.panel.is_open() => self.center.close(&self.worker)?,
            Command::ControlCenter => {
                self.finder.close()?;
                let gap = (10.0 * look.scale) as i32;
                let top =
                    self.topbars.iter().find(|b| b.0 == screen.id).map_or(screen.full.y, |b| b.1.rect.y + b.1.rect.h);
                let corner = (screen.full.x + screen.full.w - gap, top + gap);
                self.center.open(&self.gpu, &self.worker, look, corner)?;
            }
            Command::Settings if self.settings.panel.is_open() => self.settings.panel.close()?,
            Command::Settings => self.open_settings(self.settings.page)?,
            Command::Signature => {
                let area = self.dock.area();
                let look = crate::shell::look(&self.dock, area.dpi);
                let (x, y) = self.dock.window.origin();
                let shown = self.sides.shown().1;
                let beside = if shown { self.sides.areas().1 } else { self.dock.layout.bar.offset(x, y) };
                let name = sides::signature(&self.dock.behaviour().sides.signature);
                self.rename.open(&self.gpu, look, area.full, beside, name)?;
            }
            Command::Search if self.finder.panel.is_open() => self.finder.close()?,
            Command::Search => {
                self.center.close(&self.worker)?;
                self.finder.open(&self.gpu, &self.worker, look, screen.full)?;
            }
            _ => {
                if !system::run(command) {
                    self.dock.execute(command);
                }
            }
        }
        Ok(())
    }

    /// After a change to the config files, the theme or the monitor.
    fn apply_settings(&mut self) -> Result<()> {
        let screens = monitors();
        let MonitorArea { full, dpi, .. } = screens[0];
        let main_look = look(&self.dock, dpi);
        let behaviour = self.dock.behaviour();
        let wanted = if behaviour.topbar.enabled { screens.as_slice() } else { &[] };
        self.topbars.retain(|b| wanted.iter().any(|m| m.id == b.0));
        let bright = !wanted.is_empty() && self.is_wallpaper_bright(full, main_look.scale).0;
        for m in wanted {
            let i = match self.topbars.iter().position(|b| b.0 == m.id) {
                Some(i) => i,
                None => {
                    self.topbars.push((m.id, TopBar::new(&self.compositor)?));
                    self.topbars.len() - 1
                }
            };
            let look = look(&self.dock, m.dpi);
            self.topbars[i].1.place(&self.gpu, look, m.full, bright)?;
        }
        // The primary monitor may have changed.
        self.topbars.sort_by_key(|b| screens.iter().position(|m| m.id == b.0));
        self.edges.place(behaviour.corners, &screens, self.dock.area().id)?;
        self.edges.raise();
        if behaviour.cursor.style == CursorStyle::Cyber {
            if let Err(e) = cursor::apply(dpi, behaviour.cursor.color) {
                log::line(format_args!("could not change the pointer: {e}"));
            }
        } else {
            cursor::restore();
        }
        let look = main_look;
        let bar = self.topbars.first().map(|b| b.1.rect);
        if let Some(bar) = bar.filter(|_| behaviour.island.enabled) {
            if self.island.is_none() {
                self.island = Some(Island::new(&self.compositor, look)?);
                self.volume = VolumeWatch::start(self.finder.panel.window.notifier()).ok();
                self.worker.ask(Job::Media);
            }
            if let Some(island) = &mut self.island {
                island.place(&self.gpu, look, bar)?;
            }
        } else {
            (self.island, self.volume) = (None, None);
        }
        let w = behaviour.windows;
        keyhook::choose_keys(w.alt_tab, w.win_tab, w.tiling);
        if !(w.alt_tab || w.win_tab || w.tiling) {
            self.hook = None;
        } else if self.hook.is_none() {
            self.hook = KeyHook::install(self.finder.panel.window.notifier());
            if self.hook.is_none() {
                log::line(format_args!("could not take over the keyboard shortcuts"));
            }
        }
        if behaviour.search.hotkey != self.hotkey {
            self.hotkey = behaviour.search.hotkey;
            self.hotkey_works = register_hotkey(&self.finder.panel.window, HOTKEY_SEARCH, &self.hotkey);
            if !self.hotkey_works {
                log::line(format_args!("hotkey {} is invalid or used by another program", self.hotkey));
            }
        }
        if !behaviour.search.clipboard_history {
            self.finder.forget_copies();
        }
        let facts = self.facts();
        self.settings.refresh(&self.gpu, main_look, &facts)?;
        self.place_sides(apps::fullscreen_monitor())
    }

    /// Decides between white and black text at the top and at the bottom.
    fn is_wallpaper_bright(&mut self, full: Rect, scale: f32) -> (bool, bool) {
        let now = Wallpaper::current();
        if self.wallpaper.as_ref().is_none_or(|w| w.0 != now) {
            let h = (crate::topbar::HEIGHT * scale) as i32;
            let bright = |y, h| now.part((full.w, full.h), Rect { x: 0, y, w: full.w, h }).brightness() > 0.62;
            let (top, bottom) = (bright(0, h), bright(full.h - 2 * h, 2 * h));
            self.wallpaper = Some((now, top, bottom));
        }
        self.wallpaper.as_ref().map_or((false, false), |w| (w.1, w.2))
    }

    fn tick(&mut self) -> Result<()> {
        let saving = self.dock.effects.battery_saver;
        self.finder.panel.window.set_timer(TIMER_TICK, TICK_MS * if saving { 3 } else { 1 });
        if apps::fullscreen_monitor().is_some() {
            return Ok(());
        }
        self.sides.tick(&self.gpu)?;
        self.ticks = self.ticks.wrapping_add(1);
        self.keep_pointer();
        if self.ticks % SLOW_TICKS == 1 {
            let wanted = self.dock.behaviour().dock;
            if wanted.badges {
                // Numbers in window titles change without any notification.
                self.dock.update_badges()?;
                self.worker.ask(Job::Notices);
            }
            if wanted.recycle_bin {
                self.worker.ask(Job::Bin);
            }
        }
        Ok(())
    }

    /// Windows brings its own pointer back now and then without a word.
    fn keep_pointer(&mut self) {
        let cursor = self.dock.behaviour().cursor;
        // If we cannot recognise our own pointer, setting it all the time would be a waste.
        let due = self.pointer_known || self.ticks % 15 == 0;
        if cursor.style != CursorStyle::Cyber || !due || cursor::is_ours() {
            return;
        }
        if let Err(e) = cursor::apply(monitors()[0].dpi, cursor.color) {
            log::line(format_args!("could not change the pointer: {e}"));
        }
        self.pointer_known = cursor::is_ours();
    }

    /// Follows the dock when it grows, moves or hides.
    fn place_sides(&mut self, filled: Option<isize>) -> Result<()> {
        let area = self.dock.area();
        let behaviour = self.dock.behaviour();
        let (x, y) = self.dock.window.origin();
        let look = look(&self.dock, area.dpi);
        let bright = match &self.wallpaper {
            Some(known) => known.2,
            None => self.is_wallpaper_bright(area.full, look.scale).1,
        };
        let place = sides::Place {
            screen: area.full,
            bar: self.dock.layout.bar.offset(x, y),
            stats: behaviour.sides.stats,
            signature: sides::signature(&behaviour.sides.signature),
            colors: Colors { accent: behaviour.cursor.color, dark_text: bright },
            raised: apps::desktop_in_front(),
            // Beside a dock that comes and goes there is no room of its own.
            hidden: filled == Some(area.id) || behaviour.dock.hide != Hide::Never,
        };
        self.sides.place(&self.gpu, look, place)
    }

    fn update_active(&mut self) -> Result<()> {
        let filled = apps::fullscreen_monitor();
        self.place_sides(filled)?;
        let fullscreen = filled.is_some();
        // Games keep the Alt+Tab they know.
        keyhook::pause(fullscreen);
        if let Some(island) = self.island.as_mut().filter(|i| fullscreen && i.shown.is_some()) {
            island.hide(&self.gpu)?;
        }
        self.edges.make_way(filled);
        self.topbars.iter().for_each(|b| b.1.set_visible(filled != Some(b.0)));
        if self.topbars.is_empty() {
            return Ok(());
        }
        let name = match apps::active_id() {
            None => String::new(),
            Some(id) => match &self.active {
                Some((known, name)) if *known == id => name.clone(),
                _ => {
                    let name = apps::App::from_window(&id).map(|a| a.name).unwrap_or_default();
                    self.active = Some((id, name.clone()));
                    name
                }
            },
        };
        // Our own panels are not an app; keep showing the one behind them.
        let ours = self.center.panel.is_open()
            || self.finder.panel.is_open()
            || self.menu.panel.is_open()
            || self.rename.panel.is_open()
            || self.settings.panel.is_open()
            || self.mission.is_open();
        for (_, bar) in &mut self.topbars {
            if !(name.is_empty() && ours) {
                bar.state.app = name.clone();
            }
            bar.repaint(&self.gpu)?;
        }
        Ok(())
    }

    // ---- settings ----

    pub fn facts(&self) -> settings::Facts {
        let behaviour = self.dock.behaviour();
        let theme = self.dock.config_dir().and_then(|d| std::fs::read_to_string(d.join("theme.toml")).ok());
        settings::Facts {
            signature: sides::signature(&behaviour.sides.signature),
            behaviour,
            style: *self.dock.style(),
            preset: current_preset(&theme.unwrap_or_default()),
            autostart: system::starts_with_windows(),
        }
    }

    pub fn open_settings(&mut self, page: settings::Page) -> Result<()> {
        self.center.close(&self.worker)?;
        self.finder.close()?;
        let area = monitor_at_mouse();
        let (look, facts) = (look(&self.dock, area.dpi), self.facts());
        self.settings.open(&self.gpu, look, area.full, page, &facts)
    }

    /// Nobody knows the shortcuts at first, so they are shown once.
    pub fn welcome(&mut self) -> Result<()> {
        let Some(shown) = self.dock.config_dir().map(|d| d.join("welcome-shown")) else { return Ok(()) };
        if !shown.exists() {
            let _ = std::fs::write(shown, "The list of shortcuts has been shown. Delete this file to see it again.");
            self.open_settings(settings::Page::Shortcuts)?;
        }
        Ok(())
    }

    /// Writes to the files. The watcher applies the result.
    fn change(&mut self, change: Change) -> Result<()> {
        match change {
            Change::Config(section, key, value) => self.dock.set_value(section, key, &value),
            Change::Theme(section, key, value) => {
                self.dock.edit("theme.toml", |text| with_value(text, section, key, &value));
            }
            Change::Preset(name) => self.dock.edit("theme.toml", |text| {
                let plain = settings::THEME_VALUES
                    .iter()
                    .fold(text.to_string(), |text, (section, key)| without_value(&text, section, key));
                with_preset(&plain, name)
            }),
            Change::Run(command) => {
                self.execute(command)?;
                // Not in a file, so nothing else would notice.
                let (look, facts) = (self.settings.panel.look, self.facts());
                self.settings.refresh(&self.gpu, look, &facts)?;
            }
        }
        Ok(())
    }

    // ---- the dock's menus ----

    /// A right click on the dock. The files an app opened lately take a moment to find.
    fn prepare_menu(&mut self, wanted: Option<String>) -> Result<()> {
        self.close_preview()?;
        if wanted.as_ref().is_some_and(|p| self.dock.items.iter().any(|i| i.app.path == *p && i.place.is_some())) {
            return self.open_menu(wanted, vec![]);
        }
        let id =
            wanted.as_ref().and_then(|p| self.dock.items.iter().find(|i| i.app.path == *p)).map(|i| i.app.id.clone());
        match (wanted, id) {
            (Some(path), Some(id)) => {
                self.menu_for = Some(path.clone());
                self.worker.ask(Job::Recent(path, id));
                self.menu.panel.window.set_timer(TIMER_MENU, MENU_WAIT_MS);
                Ok(())
            }
            _ => self.open_menu(None, vec![]),
        }
    }

    pub fn open_menu(&mut self, app: Option<String>, files: Vec<(String, String)>) -> Result<()> {
        let area = self.dock.area();
        let look = look(&self.dock, area.dpi);
        let (x, y) = self.dock.window.origin();
        let l = &self.dock.layout;
        let gap = (8.0 * l.scale) as i32;
        let i = app.as_ref().and_then(|p| self.dock.items.iter().position(|i| i.app.path == *p));
        let above = |i: usize| {
            let (center, size) = self.dock.pose.icons[i];
            (x + center as i32, y + (l.icon_bottom - size) as i32 - gap)
        };
        let (anchor, rows) = match i {
            Some(i) if self.dock.items[i].place.is_some() => {
                let place = self.dock.items[i].place.unwrap_or(Place::Bin);
                let path = &self.dock.items[i].app.path;
                let new = match place {
                    Place::Downloads => files::newest(std::path::Path::new(path), 10),
                    Place::Bin => vec![],
                };
                (above(i), menu::for_place(place, path, new, files::in_bin()))
            }
            Some(i) => {
                let item = &self.dock.items[i];
                let front = apps::foreground();
                let windows = item.windows.iter().map(|&w| {
                    let title = thumbs::title(w);
                    let title = if title.is_empty() { item.app.name.clone() } else { title };
                    (w, title, w == front, apps::is_minimized(w))
                });
                let facts = AppFacts {
                    name: item.app.name.clone(),
                    pinned: item.pinned,
                    windows: windows.collect(),
                    files,
                    program: item.app.id.exe.clone().filter(|e| std::path::Path::new(e).is_file()),
                };
                (above(i), menu::for_app(facts))
            }
            None => {
                let mut rows: Vec<Row> = self.dock.notes().into_iter().map(Row::Note).collect();
                rows.push(Row::Line);
                for c in command::DOCK_MENU {
                    if *c == Command::Quit {
                        rows.push(Row::Line);
                    }
                    let title = match c {
                        Command::Autostart if system::starts_with_windows() => "Do not start with Windows",
                        Command::Autostart => "Start with Windows",
                        c => command::get(*c).title,
                    };
                    rows.push(Row::Item(None, title.into(), Action::Run(*c)));
                }
                ((mouse_position().0, y + l.bar.y - gap), rows)
            }
        };
        self.menu.open(&self.gpu, look, area.full, anchor, app, rows)
    }

    pub fn act(&mut self, action: Action) -> Result<()> {
        // Apps may have come and gone while the menu was open.
        let i = self.menu.app.as_ref().and_then(|p| self.dock.items.iter().position(|i| i.app.path == *p));
        match (action, i) {
            (Action::Window(w), _) => apps::switch_to(w),
            (Action::File(path), _) => system::open(&path, ""),
            (Action::ShowInFolder(path), _) => system::open("explorer.exe", &format!("/select,\"{path}\"")),
            (Action::EmptyBin, _) => files::empty_bin(),
            (Action::Run(command), _) => self.execute(command)?,
            (Action::Launch, Some(i)) => self.dock.launch(i),
            (Action::Pin(on), Some(i)) => self.dock.set_pinned(i, on)?,
            (Action::CloseAll, Some(i)) => self.dock.items[i].windows.iter().for_each(|w| apps::close(*w)),
            _ => {}
        }
        Ok(())
    }

    // ---- windows ----

    /// Win and an arrow key: sends the active window to the next place in that direction.
    fn snap(&mut self, side: Side) -> Result<()> {
        let window = apps::foreground();
        // Never the desktop or one of our own panels.
        if !self.dock.items.iter().any(|i| i.windows.contains(&window)) {
            return Ok(());
        }
        self.snap_window(window, side);
        Ok(())
    }

    pub fn snap_window(&mut self, window: isize, side: Side) {
        let near = |a: i32, b: i32| (a - b).abs() <= 6;
        let now = tile::frame(window);
        // Is it still where we put it, or on its way there?
        let known =
            self.tiled.get(&window).copied().filter(|t| {
                t.since.elapsed().as_millis() < 500 || (near(now.x, t.target.x) && near(now.y, t.target.y))
            });
        let maximized = tile::is_maximized(window);
        let zone = if maximized { Zone::Maximized } else { known.map_or(Zone::Free, |t| t.zone) };
        let original = known.map_or(now, |t| t.original);
        let work = monitor_of(window).work;
        let gap = self.dock.behaviour().windows.tile_gap as f32 * self.dock.layout.scale;
        let animate = self.dock.animate();
        let next = zones::next(zone, side);
        match next {
            Zone::Minimized => apps::minimize(window),
            Zone::Maximized => tile::maximize(window),
            Zone::Free if maximized => tile::restore(window),
            Zone::Free => {
                self.tiled.remove(&window);
                tile::glide(window, original, animate);
            }
            Zone::Part(column, row) if tile::can_resize(window) => {
                let target = zones::place(column, row, work, gap as i32);
                if self.tiled.len() > 200 {
                    self.tiled.clear();
                }
                self.tiled.insert(window, Tiled { zone: next, target, original, since: Instant::now() });
                tile::glide(window, target, animate);
            }
            Zone::Part(..) => {}
        }
    }

    /// Every open window with the app it belongs to, most recent first.
    fn all_windows(&self) -> Vec<(isize, String)> {
        // The dock already knows every window; only their order has to be asked for.
        let path = |w: isize| self.dock.items.iter().find(|i| i.windows.contains(&w)).map(|i| i.app.path.clone());
        apps::stacking_order().into_iter().filter_map(|w| Some((w, path(w)?))).collect()
    }

    pub fn switch(&mut self, key: SwitchKey) -> Result<()> {
        match key {
            SwitchKey::Next | SwitchKey::Previous => {
                let back = key == SwitchKey::Previous;
                if !self.switching {
                    let started = Instant::now();
                    let active = apps::foreground();
                    self.close_preview()?;
                    self.mission.close(None)?;
                    self.menu.panel.close()?;
                    self.center.close(&self.worker)?;
                    self.finder.close()?;
                    self.switcher.set(self.all_windows(), false);
                    if self.switcher.is_empty() {
                        keyhook::finished();
                        return Ok(());
                    }
                    self.switching = true;
                    self.switch_started = Some(started);
                    // From the desktop, the first window is already the right one.
                    if self.switcher.windows()[0] == active || back {
                        self.switcher.step(&self.gpu, if back { -1 } else { 1 })?;
                    }
                    // Get ready while waiting whether this is only a quick tap.
                    let screen = monitor_at_mouse();
                    let look = look(&self.dock, screen.dpi);
                    self.switcher.prepare(&self.gpu, &self.worker, look, screen.full, None)?;
                    let used = started.elapsed().as_millis() as u32;
                    self.switcher.panel.window.set_timer(TIMER_SHOW, SHOW_AFTER_MS.saturating_sub(used).max(1));
                    return Ok(());
                }
                self.switcher.step(&self.gpu, if back { -1 } else { 1 })?;
            }
            SwitchKey::Choose if self.switching => {
                self.switching = false;
                self.switcher.choose()?;
            }
            SwitchKey::Cancel if self.switching => {
                self.switching = false;
                self.switcher.close()?;
            }
            _ => {}
        }
        Ok(())
    }

    /// Follows the mouse over the dock: opens, changes or closes the previews.
    pub fn update_preview(&mut self) -> Result<()> {
        if self.switching || !self.dock.behaviour().windows.dock_previews {
            return Ok(());
        }
        let busy = self.mission.is_open()
            || self.menu.panel.is_open()
            || self.menu_for.is_some()
            || self.dock.is_dragging()
            || self.center.panel.is_open()
            || self.finder.panel.is_open();
        let hovered = self.dock.hovered.filter(|_| !busy).and_then(|i| self.dock.items.get(i));
        let wanted = hovered.filter(|i| !i.windows.is_empty()).map(|i| i.app.path.clone());
        let open = self.switcher.panel.is_open();
        match wanted {
            Some(path) if self.preview.as_ref() == Some(&path) => self.preview_closing = false,
            Some(path) => {
                (self.preview, self.preview_closing) = (Some(path), false);
                if open {
                    self.open_preview()?;
                } else {
                    self.switcher.panel.window.set_timer(TIMER_PREVIEW_OPEN, PREVIEW_OPEN_MS);
                }
            }
            None if open => self.close_preview_soon(),
            None => self.preview = None,
        }
        Ok(())
    }

    fn open_preview(&mut self) -> Result<()> {
        let Some(path) = self.preview.clone().filter(|_| !self.switching) else { return Ok(()) };
        let Some(i) = self.dock.items.iter().position(|i| i.app.path == path) else { return Ok(()) };
        let windows: Vec<_> = self.dock.items[i].windows.iter().map(|w| (*w, path.clone())).collect();
        if windows.is_empty() {
            return Ok(());
        }
        let screen = self.dock.area();
        let look = look(&self.dock, screen.dpi);
        let (x, y) = self.dock.window.origin();
        let l = &self.dock.layout;
        // Above the icon at its largest and the name on top of it.
        let bottom = y as f32 + l.icon_bottom - l.icon_max as f32 - 46.0 * l.scale;
        let anchor = (x + self.dock.pose.icons[i].0 as i32, bottom as i32);
        self.switcher.set(windows, true);
        self.switcher.prepare(&self.gpu, &self.worker, look, screen.full, Some(anchor))?;
        self.switcher.show()
    }

    fn close_preview_soon(&mut self) {
        if !self.preview_closing {
            self.preview_closing = true;
            self.switcher.panel.window.set_timer(TIMER_PREVIEW_CLOSE, PREVIEW_CLOSE_MS);
        }
    }

    fn close_preview(&mut self) -> Result<()> {
        (self.preview, self.preview_closing) = (None, false);
        if self.switcher.over_dock { self.switcher.close() } else { Ok(()) }
    }
}

pub fn look(dock: &Dock, dpi: u32) -> Look {
    Look {
        style: *dock.style(),
        scale: dpi as f32 / 96.0,
        animate: dock.animate(),
        glass: popups_transparent(dock),
        accent: Accent::new(dock.behaviour().cursor.color),
    }
}

/// Panels bring their own picture of the screen, so battery saver does not matter.
fn popups_transparent(dock: &Dock) -> bool {
    use marsa_config::Transparency::*;
    match dock.behaviour().effects.transparency {
        System => dock.effects.transparency_enabled && !dock.effects.high_contrast,
        On => true,
        Off => false,
    }
}

/// Makes any text safe inside a web address.
fn encode(text: &str) -> String {
    text.bytes()
        .map(|b| match b {
            b'a'..=b'z' | b'A'..=b'Z' | b'0'..=b'9' | b'-' | b'_' | b'.' => (b as char).to_string(),
            _ => format!("%{b:02X}"),
        })
        .collect()
}
