//! The settings window. Everything in it ends up in config.toml or theme.toml, so the files
//! and this window always agree.
use crate::popover::{Accent, Look, Popover, TIMER_HIDE};
use anyhow::Result;
use marsa_config::{Behaviour, Corner, CursorStyle, Hide, PRESETS, TaskbarMode};
use marsa_core::command::Command;
use marsa_core::layout::Rect;
use marsa_core::style::{Rgb, Style};
use marsa_platform::event::Event;
use marsa_ui::canvas::{Align, Area, Canvas, Font, WHITE, glyph, white};
use marsa_ui::{Compositor, Gpu};

pub const SIZE: (f32, f32) = (780.0, 564.0);
const SIDE: f32 = 184.0;
const HEAD: f32 = 58.0;
const ROW: f32 = 49.0;
/// Right end of all controls.
const END: f32 = SIZE.0 - 26.0;
const SLIDER: f32 = 180.0;
const STEPPER: f32 = 196.0;

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Page {
    Look,
    Dock,
    Windows,
    Shortcuts,
}

const PAGES: [(Page, &str, char); 4] = [
    (Page::Look, "Look", glyph::COLORS),
    (Page::Dock, "Dock and desktop", glyph::APP),
    (Page::Windows, "Windows", glyph::WINDOWS),
    (Page::Shortcuts, "Shortcuts", glyph::KEYBOARD),
];

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Key {
    Theme,
    Accent,
    Tint,
    Darkness,
    Icons,
    IconSize,
    Zoom,
    Pointer,
    AlwaysVisible,
    Taskbar,
    Badges,
    Downloads,
    Bin,
    Stats,
    Signature,
    TopBar,
    Island,
    Autostart,
    AltTab,
    Previews,
    WinTab,
    Tiling,
    Gap,
    Corner(usize),
    /// Only something to read.
    None,
}

#[derive(Clone, Debug, PartialEq)]
pub enum Control {
    Toggle(bool),
    /// All choices side by side.
    Segments(Vec<&'static str>, Option<usize>),
    /// One choice at a time.
    Stepper(Vec<&'static str>, usize),
    /// Lowest, highest, step, value, unit.
    Slider(f32, f32, f32, f32, &'static str),
    Colors(&'static [Rgb], Rgb),
    Button(String),
    Keys(&'static str),
}

#[derive(Clone, Debug, PartialEq)]
pub struct Row {
    pub key: Key,
    pub title: &'static str,
    pub detail: &'static str,
    pub control: Control,
}

/// What the user did, ready to be carried out.
#[derive(Clone, Debug, PartialEq)]
pub enum Change {
    /// Section, name and value.
    Config(&'static str, &'static str, String),
    Theme(&'static str, &'static str, String),
    Preset(&'static str),
    Run(Command),
}

const ACCENTS: [Rgb; 8] = [
    Rgb(0xFF, 0x1A, 0x36),
    Rgb(0xFF, 0x7A, 0x1A),
    Rgb(0xFF, 0xD2, 0x1A),
    Rgb(0x1A, 0xFF, 0x8C),
    Rgb(0x1A, 0xE0, 0xFF),
    Rgb(0x2F, 0x7B, 0xFF),
    Rgb(0xA6, 0x4D, 0xFF),
    Rgb(0xFF, 0x4D, 0xB8),
];
const TINTS: [Rgb; 7] = [
    Rgb(0x0A, 0x14, 0x20),
    Rgb(0x00, 0x00, 0x00),
    Rgb(0x3A, 0x06, 0x10),
    Rgb(0x06, 0x30, 0x20),
    Rgb(0x24, 0x12, 0x4A),
    Rgb(0x4A, 0x50, 0x5C),
    Rgb(0xF6, 0xF6, 0xF8),
];
const CORNERS: [(Corner, &str, &str); 7] = [
    (Corner::None, "none", "Nothing"),
    (Corner::Overview, "overview", "Overview"),
    (Corner::ShowDesktop, "show_desktop", "Show desktop"),
    (Corner::ControlCenter, "control_center", "Control Center"),
    (Corner::Search, "search", "Search"),
    (Corner::Screenshot, "screenshot", "Screenshot"),
    (Corner::Lock, "lock", "Lock"),
];
const TASKBARS: [(TaskbarMode, &str); 3] =
    [(TaskbarMode::Hidden, "hidden"), (TaskbarMode::AutoHide, "auto-hide"), (TaskbarMode::Keep, "keep")];
const CORNER_KEYS: [&str; 4] = ["top_left", "top_right", "bottom_left", "bottom_right"];

/// Values of theme.toml that this window changes. Choosing another theme drops them.
pub const THEME_VALUES: [(&str, &str); 5] = [
    ("material", "tint"),
    ("material", "tint_opacity"),
    ("dock", "icon_style"),
    ("dock", "icon_size"),
    ("dock", "magnification"),
];

/// Everything the window shows.
#[derive(Clone, Debug, PartialEq)]
pub struct Facts {
    pub behaviour: Behaviour,
    pub style: Style,
    pub preset: String,
    pub signature: String,
    pub autostart: bool,
}

pub fn rows(page: Page, f: &Facts) -> Vec<Row> {
    let row = |key, title, detail, control| Row { key, title, detail, control };
    let toggle = |key, title, detail, on| row(key, title, detail, Control::Toggle(on));
    let (b, s) = (&f.behaviour, &f.style);
    let c = &b.corners;
    match page {
        Page::Look => {
            let themes = PRESETS.iter().map(|p| p.1).collect();
            let theme = PRESETS.iter().position(|p| p.0 == f.preset);
            let icons = Control::Segments(vec!["Tiles", "Original"], Some(usize::from(!s.tiles)));
            let pointer =
                Control::Segments(vec!["Cyber", "Windows"], Some(usize::from(b.cursor.style == CursorStyle::Windows)));
            vec![
                row(Key::Theme, "Theme", "Where the look starts", Control::Segments(themes, theme)),
                row(
                    Key::Accent,
                    "Neon colour",
                    "Pointer, meters and highlights",
                    Control::Colors(&ACCENTS, b.cursor.color),
                ),
                row(Key::Tint, "Glass colour", "", Control::Colors(&TINTS, s.tint)),
                row(
                    Key::Darkness,
                    "Glass strength",
                    "Clear on the left, solid on the right",
                    Control::Slider(0.0, 95.0, 5.0, s.tint_opacity * 100.0, "%"),
                ),
                row(Key::Icons, "Icon shape", "All icons on the same rounded square", icons),
                row(Key::IconSize, "Icon size", "", Control::Slider(28.0, 72.0, 2.0, s.icon_size, "")),
                row(
                    Key::Zoom,
                    "Growth under the mouse",
                    "",
                    Control::Slider(100.0, 220.0, 5.0, s.magnification * 100.0, "%"),
                ),
                row(Key::Pointer, "Mouse pointer", "", pointer),
            ]
        }
        Page::Dock => vec![
            toggle(
                Key::AlwaysVisible,
                "Dock always visible",
                "Off: it hides behind large windows",
                b.dock.hide == Hide::Never,
            ),
            row(
                Key::Taskbar,
                "Taskbar of Windows",
                "With the small icons beside the clock",
                Control::Segments(
                    vec!["Hidden", "At the edge", "Always"],
                    TASKBARS.iter().position(|t| t.0 == b.taskbar.mode),
                ),
            ),
            toggle(Key::Badges, "New message numbers", "Red numbers on the icons", b.dock.badges),
            toggle(Key::Downloads, "Downloads in the dock", "", b.dock.downloads),
            toggle(Key::Bin, "Recycle Bin in the dock", "", b.dock.recycle_bin),
            toggle(Key::Stats, "Computer meters", "Processor, memory and network", b.sides.stats),
            row(Key::Signature, "Signature", "Your name beside the dock", Control::Button(f.signature.clone())),
            toggle(Key::TopBar, "Top bar", "Clock, battery and Control Center", b.topbar.enabled),
            toggle(Key::Island, "Music and volume pill", "In the middle of the top bar", b.island.enabled),
            toggle(Key::Autostart, "Start with Windows", "", f.autostart),
        ],
        Page::Windows => {
            let mut rows = vec![
                toggle(Key::AltTab, "Alt+Tab with previews", "Off: the one of Windows", b.windows.alt_tab),
                toggle(
                    Key::Previews,
                    "Previews above the dock",
                    "When the mouse rests on an app",
                    b.windows.dock_previews,
                ),
                toggle(Key::WinTab, "Win+Tab for Overview", "Off: Task View of Windows", b.windows.win_tab),
                toggle(Key::Tiling, "Win+arrows move windows", "Halves, thirds and quarters", b.windows.tiling),
                row(
                    Key::Gap,
                    "Space between those windows",
                    "",
                    Control::Slider(0.0, 32.0, 2.0, b.windows.tile_gap as f32, ""),
                ),
            ];
            let titles = ["Upper left corner", "Upper right corner", "Lower left corner", "Lower right corner"];
            for (i, now) in [c.top_left, c.top_right, c.bottom_left, c.bottom_right].into_iter().enumerate() {
                let names = CORNERS.iter().map(|c| c.2).collect();
                let at = CORNERS.iter().position(|c| c.0 == now).unwrap_or(0);
                let detail = if i == 0 { "What pushing the mouse there does" } else { "" };
                rows.push(row(Key::Corner(i), titles[i], detail, Control::Stepper(names, at)));
            }
            rows
        }
        Page::Shortcuts => [
            ("Search", "Apps, sums, commands and the web", "Alt + Space"),
            ("All windows", "Or the mouse in the upper left corner", "Win + Tab"),
            ("Switch windows", "Hold Alt and press Tab again", "Alt + Tab"),
            ("Half of the screen", "Again: two thirds, then one third", "Win + \u{2190} \u{2192}"),
            ("Quarter, maximize, back", "", "Win + \u{2191} \u{2193}"),
            ("Menu of an app", "Its windows and recent files", "Right click its icon"),
            ("One more window", "", "Middle click its icon"),
            ("Move, delete or open files", "Onto Downloads, the bin or an app", "Drop them on the dock"),
            ("Change the order", "Works for apps kept in the dock", "Drag an icon"),
        ]
        .into_iter()
        .map(|(title, detail, keys)| row(Key::None, title, detail, Control::Keys(keys)))
        .collect(),
    }
}

/// `value`: 0 or 1 for switches, the number of a choice, or the value of a slider.
pub fn change(key: Key, value: f32) -> Option<Change> {
    let i = value as usize;
    let on = |section, name| Some(Change::Config(section, name, (value > 0.5).to_string()));
    let hex = |c: &Rgb| format!("\"#{:02X}{:02X}{:02X}\"", c.0, c.1, c.2);
    let text = |t: &str| format!("\"{t}\"");
    match key {
        Key::Theme => PRESETS.get(i).map(|p| Change::Preset(p.0)),
        Key::Accent => ACCENTS.get(i).map(|c| Change::Config("cursor", "color", hex(c))),
        Key::Tint => TINTS.get(i).map(|c| Change::Theme("material", "tint", hex(c))),
        Key::Darkness => Some(Change::Theme("material", "tint_opacity", format!("{:.2}", value / 100.0))),
        Key::Icons => Some(Change::Theme("dock", "icon_style", text(if i == 0 { "tile" } else { "original" }))),
        Key::IconSize => Some(Change::Theme("dock", "icon_size", format!("{value:.0}"))),
        Key::Zoom => Some(Change::Theme("dock", "magnification", format!("{:.2}", value / 100.0))),
        Key::Pointer => Some(Change::Config("cursor", "style", text(if i == 0 { "cyber" } else { "windows" }))),
        Key::AlwaysVisible => Some(Change::Config("dock", "hide", text(if i == 1 { "never" } else { "smart" }))),
        Key::Taskbar => TASKBARS.get(i).map(|t| Change::Config("taskbar", "mode", text(t.1))),
        Key::Badges => on("dock", "badges"),
        Key::Downloads => on("dock", "downloads"),
        Key::Bin => on("dock", "recycle_bin"),
        Key::Stats => on("sides", "stats"),
        Key::Signature => Some(Change::Run(Command::Signature)),
        Key::TopBar => on("topbar", "enabled"),
        Key::Island => on("island", "enabled"),
        Key::Autostart => Some(Change::Run(Command::Autostart)),
        Key::AltTab => on("windows", "alt_tab"),
        Key::Previews => on("windows", "dock_previews"),
        Key::WinTab => on("windows", "win_tab"),
        Key::Tiling => on("windows", "tiling"),
        Key::Gap => Some(Change::Config("windows", "tile_gap", format!("{value:.0}"))),
        Key::Corner(n) => Some(Change::Config("corners", CORNER_KEYS[n], text(CORNERS.get(i)?.1))),
        Key::None => None,
    }
}

fn row_area(i: usize) -> Area {
    Area::new(SIDE + 20.0, HEAD + i as f32 * ROW, SIZE.0 - SIDE - 34.0, ROW)
}

fn page_area(i: usize) -> Area {
    Area::new(12.0, HEAD + i as f32 * 40.0, SIDE - 20.0, 36.0)
}

fn file_area(i: usize) -> Area {
    Area::new(12.0, SIZE.1 - 106.0 + i as f32 * 30.0, SIDE - 20.0, 28.0)
}

fn close_area() -> Area {
    Area::new(SIZE.0 - 46.0, 14.0, 30.0, 30.0)
}

/// Rough, but the same for drawing and for clicking.
fn text_room(text: &str) -> f32 {
    text.chars().count() as f32 * 7.0 + 22.0
}

/// The clickable parts of a control.
fn parts(i: usize, control: &Control) -> Vec<Area> {
    let y = row_area(i).y + ROW / 2.0;
    let from_right = |widths: Vec<f32>, gap: f32, h: f32| -> Vec<Area> {
        let mut x = END - widths.iter().sum::<f32>() - gap * (widths.len() as f32 - 1.0);
        widths
            .into_iter()
            .map(|w| {
                x += w + gap;
                Area::new(x - w - gap, y - h / 2.0, w, h)
            })
            .collect()
    };
    match control {
        Control::Toggle(_) => from_right(vec![44.0], 0.0, 26.0),
        Control::Segments(names, _) => from_right(names.iter().map(|n| text_room(n)).collect(), 0.0, 30.0),
        Control::Stepper(..) => from_right(vec![30.0, STEPPER - 60.0, 30.0], 0.0, 30.0),
        Control::Slider(..) => vec![Area::new(END - 52.0 - SLIDER, y - 14.0, SLIDER, 28.0)],
        Control::Colors(all, _) => from_right(vec![24.0; all.len()], 9.0, 24.0),
        Control::Button(text) => from_right(vec![text_room(text).max(90.0)], 0.0, 30.0),
        Control::Keys(text) => from_right(vec![text_room(text)], 0.0, 28.0),
    }
}

pub fn paint(c: &Canvas, page: Page, rows: &[Row], hovered: Option<usize>, accent: Accent) {
    // Cut out of the whole panel, to follow its round corners.
    c.clipped(Area::new(0.0, 0.0, SIDE, SIZE.1), |c| {
        c.fill(Area::new(0.0, 0.0, SIZE.0, SIZE.1), 20.0, white(0.05));
    });
    c.text(Area::new(24.0, 16.0, 140.0, 28.0), "Settings", 17.0, true, Align::Left, WHITE);
    for (i, (p, name, sign)) in PAGES.iter().enumerate() {
        let a = page_area(i);
        let ink = if *p == page {
            c.fill(a, 9.0, accent.fill);
            accent.text
        } else {
            WHITE
        };
        c.glyph((a.x + 20.0, a.y + a.h / 2.0), *sign, 14.0, ink);
        c.text(Area::new(a.x + 38.0, a.y, a.w - 42.0, a.h), name, 13.0, *p == page, Align::Left, ink);
    }
    let version = concat!("Marsa ", env!("CARGO_PKG_VERSION"));
    let line = Area::new(24.0, SIZE.1 - 134.0, SIDE - 36.0, 20.0);
    c.text(line, version, 11.0, false, Align::Left, white(0.4));
    let more =
        [("Edit config.toml", glyph::DOCUMENT), ("Edit theme.toml", glyph::DOCUMENT), ("Quit Marsa", glyph::POWER)];
    for (i, (name, sign)) in more.iter().enumerate() {
        let a = file_area(i);
        c.glyph((a.x + 20.0, a.y + a.h / 2.0), *sign, 11.0, white(0.6));
        c.text(Area::new(a.x + 38.0, a.y, a.w - 42.0, a.h), name, 11.5, false, Align::Left, white(0.7));
    }
    let title = PAGES.iter().find(|p| p.0 == page).map_or("", |p| p.1);
    c.text(Area::new(SIDE + 30.0, 14.0, 300.0, 32.0), title, 17.0, true, Align::Left, WHITE);
    c.glyph(close_area().center(), glyph::CLOSE, 11.0, white(0.8));

    for (i, row) in rows.iter().enumerate() {
        let a = row_area(i);
        if hovered == Some(i) && row.key != Key::None {
            c.fill(a.inset(2.0), 10.0, white(0.05));
        }
        if i > 0 {
            c.fill(Area::new(a.x + 10.0, a.y, a.w - 20.0, 1.0), 0.0, white(0.08));
        }
        let text = Area::new(a.x + 10.0, a.y, 260.0, a.h);
        if row.detail.is_empty() {
            c.text(text, row.title, 13.5, false, Align::Left, WHITE);
        } else {
            c.text(Area { y: a.y + 6.0, h: 20.0, ..text }, row.title, 13.5, false, Align::Left, WHITE);
            c.text(Area { y: a.y + 25.0, h: 17.0, ..text }, row.detail, 11.0, false, Align::Left, white(0.55));
        }
        paint_control(c, i, &row.control, accent);
    }
}

fn paint_control(c: &Canvas, i: usize, control: &Control, accent: Accent) {
    let parts = parts(i, control);
    let whole = |parts: &[Area]| {
        let (a, b) = (parts[0], parts[parts.len() - 1]);
        Area::new(a.x, a.y, b.x + b.w - a.x, a.h)
    };
    match control {
        Control::Toggle(on) => {
            let a = parts[0];
            c.fill(a, 13.0, if *on { accent.fill } else { white(0.2) });
            c.circle((if *on { a.x + a.w - 13.0 } else { a.x + 13.0 }, a.y + 13.0), 10.5, WHITE);
        }
        Control::Segments(names, now) => {
            c.fill(whole(&parts), 9.0, white(0.1));
            for (n, (a, name)) in parts.iter().zip(names).enumerate() {
                let chosen = *now == Some(n);
                if chosen {
                    c.fill(a.inset(2.0), 7.5, accent.fill);
                }
                let ink = if chosen { accent.text } else { white(0.85) };
                c.text(*a, name, 12.0, chosen, Align::Center, ink);
            }
        }
        Control::Stepper(names, now) => {
            c.fill(whole(&parts), 9.0, white(0.1));
            c.glyph(parts[0].center(), glyph::BACK, 10.0, WHITE);
            c.glyph(parts[2].center(), glyph::MORE, 10.0, WHITE);
            c.text(parts[1], names[*now], 12.5, true, Align::Center, WHITE);
        }
        Control::Slider(low, high, _, value, unit) => {
            let a = parts[0];
            let at = a.x + a.w * ((value - low) / (high - low)).clamp(0.0, 1.0);
            let y = a.y + a.h / 2.0;
            c.fill(Area::new(a.x, y - 2.5, a.w, 5.0), 2.5, white(0.2));
            c.fill(Area::new(a.x, y - 2.5, (at - a.x).max(5.0), 5.0), 2.5, accent.fill);
            c.circle((at, y), 9.5, [0.0, 0.0, 0.0, 0.25]);
            c.circle((at, y), 8.5, WHITE);
            let text = format!("{value:.0}{unit}");
            c.text(Area::new(END - 46.0, a.y, 46.0, a.h), &text, 12.0, false, Align::Right, white(0.8));
        }
        Control::Colors(all, now) => {
            for (a, color) in parts.iter().zip(*all) {
                let ink = [color.0 as f32 / 255.0, color.1 as f32 / 255.0, color.2 as f32 / 255.0, 1.0];
                if color == now {
                    c.outline(a.inset(-3.5), 16.0, 2.0, WHITE);
                }
                c.circle(a.center(), 12.0, ink);
                c.outline(a.inset(0.5), 12.0, 1.0, white(0.25));
            }
        }
        Control::Button(text) => {
            c.fill(parts[0], 9.0, white(0.14));
            c.text(parts[0], text, 12.5, true, Align::Center, WHITE);
        }
        Control::Keys(text) => {
            c.fill(parts[0], 7.0, white(0.1));
            c.outline(parts[0].inset(0.5), 7.0, 1.0, white(0.18));
            c.write_in(Font::Text, parts[0], text, 12.0, Align::Center, WHITE);
        }
    }
}

pub struct Settings {
    pub panel: Popover,
    pub page: Page,
    rows: Vec<Row>,
    hovered: Option<usize>,
    /// Row of the slider being moved.
    dragging: Option<usize>,
}

impl Settings {
    pub fn new(compositor: &Compositor, look: Look) -> Result<Self> {
        let panel = Popover::new(compositor, look, true, 3)?;
        Ok(Self { panel, page: Page::Look, rows: vec![], hovered: None, dragging: None })
    }

    pub fn open(&mut self, gpu: &Gpu, look: Look, screen: Rect, page: Page, facts: &Facts) -> Result<()> {
        let k = look.scale;
        let (w, h) = ((SIZE.0 * k).ceil() as i32, (SIZE.1 * k).ceil() as i32);
        let rect = Rect { x: screen.x + (screen.w - w) / 2, y: screen.y + (screen.h - h) * 2 / 5, w, h };
        (self.page, self.hovered, self.dragging) = (page, None, None);
        self.rows = rows(page, facts);
        self.panel.prepare(rect, (w as f32 / 2.0, h as f32 / 2.0), look, look.style.blur.max(12.0))?;
        self.panel.set_glass(gpu, &[(Area::new(0.0, 0.0, SIZE.0, SIZE.1), 20.0)], 0.72)?;
        self.repaint(gpu)?;
        self.panel.show()
    }

    /// After a change to the files, whoever made it.
    pub fn refresh(&mut self, gpu: &Gpu, look: Look, facts: &Facts) -> Result<()> {
        if self.panel.is_open() && self.dragging.is_none() {
            self.panel.look.accent = look.accent;
            self.rows = rows(self.page, facts);
            self.repaint(gpu)?;
        }
        Ok(())
    }

    fn repaint(&mut self, gpu: &Gpu) -> Result<()> {
        let (page, rows, hovered, accent) = (self.page, &self.rows, self.hovered, self.panel.look.accent);
        self.panel.paint(gpu, |c| paint(c, page, rows, hovered, accent))
    }

    /// Middle of one part of a control in pixels, for the tests.
    pub fn point_of(&self, key: Key, part: usize) -> Option<(i32, i32)> {
        let i = self.rows.iter().position(|r| r.key == key)?;
        let (x, y) = parts(i, &self.rows[i].control).get(part)?.center();
        let k = self.panel.look.scale;
        Some(((x * k) as i32, (y * k) as i32))
    }

    /// Moves a slider to the mouse. Returns its change, if it reached another step.
    fn slide(&mut self, i: usize, x: f32) -> Option<Change> {
        let row = self.rows.get_mut(i)?;
        let a = *parts(i, &row.control).first()?;
        let Control::Slider(low, high, step, value, _) = &mut row.control else { return None };
        let wanted = *low + (*high - *low) * ((x - a.x) / a.w).clamp(0.0, 1.0);
        let wanted = (*low + ((wanted - *low) / *step).round() * *step).min(*high);
        if wanted == *value {
            return None;
        }
        *value = wanted;
        change(row.key, wanted)
    }

    fn press(&mut self, gpu: &Gpu, p: (f32, f32), facts: &Facts) -> Result<Option<Change>> {
        if close_area().contains(p) {
            self.panel.close()?;
            return Ok(None);
        }
        for (i, command) in [Command::SettingsEdit, Command::ThemeEdit, Command::Quit].into_iter().enumerate() {
            if file_area(i).contains(p) {
                self.panel.close()?;
                return Ok(Some(Change::Run(command)));
            }
        }
        if let Some(i) = (0..PAGES.len()).find(|i| page_area(*i).contains(p)) {
            (self.page, self.hovered) = (PAGES[i].0, None);
            self.rows = rows(self.page, facts);
            self.repaint(gpu)?;
            return Ok(None);
        }
        let Some(i) = (0..self.rows.len()).find(|i| row_area(*i).contains(p)) else { return Ok(None) };
        let row = &mut self.rows[i];
        // A little generous around small targets.
        let part = parts(i, &row.control).iter().position(|a| a.inset(-3.0).contains(p));
        let Some(part) = part else { return Ok(None) };
        let value = match &mut row.control {
            Control::Toggle(on) => {
                *on = !*on;
                f32::from(*on)
            }
            Control::Segments(_, now) => {
                *now = Some(part);
                part as f32
            }
            Control::Stepper(names, now) => {
                let n = names.len();
                *now = (*now + if part == 0 { n - 1 } else { 1 }) % n;
                *now as f32
            }
            Control::Colors(all, now) => {
                *now = all[part];
                part as f32
            }
            Control::Button(_) => 1.0,
            Control::Slider(..) => {
                self.dragging = Some(i);
                self.panel.window.capture_mouse(true);
                let change = self.slide(i, p.0);
                self.repaint(gpu)?;
                return Ok(change);
            }
            Control::Keys(_) => return Ok(None),
        };
        let key = row.key;
        self.repaint(gpu)?;
        Ok(change(key, value))
    }

    pub fn handle(&mut self, gpu: &Gpu, e: Event, facts: &Facts) -> Result<Option<Change>> {
        match e {
            Event::Timer(TIMER_HIDE) => self.panel.finish_closing()?,
            _ if !self.panel.is_open() => {}
            Event::Deactivated | Event::Key { code: 0x1B, .. } => {
                self.dragging = None;
                self.panel.close()?;
            }
            Event::Press { x, y } => {
                let p = self.panel.point(x, y);
                return self.press(gpu, p, facts);
            }
            Event::PointerMoved { x, y } => {
                let p = self.panel.point(x, y);
                if let Some(i) = self.dragging {
                    let change = self.slide(i, p.0);
                    if change.is_some() {
                        self.repaint(gpu)?;
                    }
                    return Ok(change);
                }
                let at = (0..self.rows.len()).find(|i| row_area(*i).contains(p));
                if at != self.hovered {
                    self.hovered = at;
                    self.repaint(gpu)?;
                }
            }
            Event::Click { .. } if self.dragging.take().is_some() => {
                self.panel.window.capture_mouse(false);
            }
            _ => {}
        }
        Ok(None)
    }
}
