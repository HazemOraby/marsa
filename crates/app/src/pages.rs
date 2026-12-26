//! The Bluetooth and Wi-Fi pages inside Control Center.
use crate::center::{HEIGHT, WIDTH};
use marsa_platform::bluetooth::Device;
use marsa_platform::wifi::{Network, Problem};
use marsa_ui::canvas::{Align, Area, Canvas, Ink, WHITE, glyph, white};

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Kind {
    Wifi,
    Bluetooth,
}

const HEAD: f32 = 58.0;
const ROW: f32 = 46.0;
const FOOT: f32 = 48.0;
/// Rows that fit between header and footer.
pub const VISIBLE: usize = ((HEIGHT - HEAD - FOOT) / ROW) as usize;

#[derive(Clone, Debug, PartialEq)]
pub enum Row {
    Device(Device),
    Network(Network),
    /// Not clickable.
    Note(String),
    /// Opens the location settings of Windows.
    AllowLocation,
}

#[derive(Clone, Debug, PartialEq)]
pub struct Page {
    pub kind: Kind,
    pub on: Option<bool>,
    pub paired: Option<Vec<Device>>,
    pub nearby: Vec<Device>,
    pub searching: bool,
    pub networks: Option<Result<Vec<Network>, Problem>>,
    /// Name of the device or network being connected.
    pub busy: Option<String>,
    pub message: Option<String>,
    /// The network waiting for its password, and what was typed so far.
    pub password: Option<(Network, String)>,
    pub scroll: usize,
    pub hovered: Option<Target>,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Target {
    Back,
    Switch,
    /// Index into `rows()`.
    Row(usize),
    Footer,
    Connect,
    Cancel,
    Nothing,
}

fn back() -> Area {
    Area::new(10.0, 12.0, 34.0, 34.0)
}

fn switch() -> Area {
    Area::new(WIDTH - 62.0, 17.0, 44.0, 24.0)
}

fn row(i: usize) -> Area {
    Area::new(8.0, HEAD + i as f32 * ROW, WIDTH - 16.0, ROW - 2.0)
}

fn footer() -> Area {
    Area::new(8.0, HEIGHT - FOOT + 2.0, WIDTH - 16.0, FOOT - 10.0)
}

const FIELD: Area = Area::new(20.0, 112.0, WIDTH - 40.0, 42.0);
const CANCEL: Area = Area::new(20.0, 172.0, (WIDTH - 52.0) / 2.0, 40.0);
const CONNECT: Area = Area::new(32.0 + CANCEL.w, 172.0, CANCEL.w, 40.0);

/// Passwords shorter than this are never valid.
const MIN_PASSWORD: usize = 8;

impl Page {
    pub fn new(kind: Kind, on: Option<bool>) -> Self {
        Self {
            kind,
            on,
            paired: None,
            nearby: vec![],
            searching: false,
            networks: None,
            busy: None,
            message: None,
            password: None,
            scroll: 0,
            hovered: None,
        }
    }

    pub fn rows(&self) -> Vec<Row> {
        let note = |t: &str| vec![Row::Note(t.into())];
        match (self.on, self.kind) {
            (None, _) => note("This computer has no such adapter"),
            (Some(false), Kind::Wifi) => note("Wi-Fi is off"),
            (Some(false), Kind::Bluetooth) => note("Bluetooth is off"),
            (_, Kind::Bluetooth) => {
                let Some(paired) = &self.paired else { return note("Looking for your devices...") };
                let mut rows: Vec<Row> = paired.iter().cloned().map(Row::Device).collect();
                if rows.is_empty() {
                    rows = note("No paired devices yet");
                }
                rows.extend(self.nearby.iter().cloned().map(Row::Device));
                rows
            }
            (_, Kind::Wifi) => match &self.networks {
                None => note("Looking for networks..."),
                Some(Err(Problem::NoAdapter)) => note("No Wi-Fi adapter found"),
                Some(Err(Problem::NeedsLocation)) => vec![
                    Row::Note("Windows hides networks until apps".into()),
                    Row::Note("may use your location".into()),
                    Row::AllowLocation,
                ],
                Some(Ok(list)) if list.is_empty() => note("No networks found"),
                Some(Ok(list)) => list.iter().cloned().map(Row::Network).collect(),
            },
        }
    }

    pub fn can_connect(&self) -> bool {
        self.password.as_ref().is_some_and(|p| (MIN_PASSWORD..=63).contains(&p.1.chars().count()))
    }

    pub fn target_at(&self, p: (f32, f32)) -> Target {
        if back().contains(p) {
            return Target::Back;
        }
        if self.password.is_some() {
            return if CONNECT.contains(p) {
                Target::Connect
            } else if CANCEL.contains(p) {
                Target::Cancel
            } else {
                Target::Nothing
            };
        }
        if switch().contains(p) {
            return Target::Switch;
        }
        if footer().contains(p) {
            return Target::Footer;
        }
        let shown = self.rows().len().saturating_sub(self.scroll).min(VISIBLE);
        (0..shown).find(|i| row(*i).contains(p)).map_or(Target::Nothing, |i| Target::Row(i + self.scroll))
    }

    pub fn scroll_by(&mut self, rows: i32) {
        let last = self.rows().len().saturating_sub(VISIBLE);
        self.scroll = (self.scroll as i32 + rows).clamp(0, last as i32) as usize;
    }

    pub fn paint(&self, c: &Canvas) {
        let hot = |t: Target| self.hovered == Some(t);
        if hot(Target::Back) {
            c.fill(back(), 17.0, white(0.18));
        }
        c.glyph(back().center(), glyph::BACK, 15.0, WHITE);
        let title = match (&self.password, self.kind) {
            (Some((n, _)), _) => &n.name,
            (_, Kind::Wifi) => "Wi-Fi",
            (_, Kind::Bluetooth) => "Bluetooth",
        };
        c.text(Area::new(52.0, 0.0, WIDTH - 124.0, HEAD), title, 16.0, true, Align::Left, WHITE);
        if self.password.is_some() {
            return self.paint_password(c);
        }
        if let Some(on) = self.on {
            let a = switch();
            c.fill(a, 12.0, if on { [0.2, 0.78, 0.35, 1.0] } else { white(0.28) });
            c.circle((if on { a.x + a.w - 12.0 } else { a.x + 12.0 }, a.y + 12.0), 10.0, WHITE);
        }

        let rows = self.rows();
        for (i, r) in rows.iter().enumerate().skip(self.scroll).take(VISIBLE) {
            let a = row(i - self.scroll);
            if hot(Target::Row(i)) && !matches!(r, Row::Note(_)) {
                c.fill(a, 14.0, white(0.16));
            }
            self.paint_row(c, a, r);
        }
        if rows.len() > VISIBLE {
            let track = VISIBLE as f32 * ROW - 8.0;
            let h = track * VISIBLE as f32 / rows.len() as f32;
            let y = HEAD + 2.0 + (track - h) * self.scroll as f32 / (rows.len() - VISIBLE) as f32;
            c.fill(Area::new(WIDTH - 6.0, y, 3.0, h), 1.5, white(0.4));
        }

        c.fill(footer(), 14.0, white(if hot(Target::Footer) { 0.24 } else { 0.12 }));
        let text = match (&self.message, self.kind) {
            (Some(m), _) => m,
            (_, Kind::Wifi) => "More Wi-Fi settings",
            (_, Kind::Bluetooth) if self.searching => "Searching for new devices...",
            (_, Kind::Bluetooth) => "Search for new devices",
        };
        c.text(footer().inset(4.0), text, 12.5, true, Align::Center, WHITE);
    }

    fn paint_row(&self, c: &Canvas, a: Area, r: &Row) {
        let line = |icon: char, name: &str, detail: &str, lit: bool, opacity: f32| {
            let middle = (a.x + 26.0, a.y + a.h / 2.0);
            let dark: Ink = [0.06, 0.08, 0.12, 1.0];
            c.circle(middle, 15.0, white(if lit { 0.95 } else { 0.18 }));
            c.glyph(middle, icon, 14.0, if lit { dark } else { white(opacity) });
            let detail_w = c.text_width(detail, 11.5, false) + 2.0;
            let name_w = a.w - 52.0 - detail_w - 20.0;
            c.text(Area::new(a.x + 50.0, a.y, name_w, a.h), name, 13.5, lit, Align::Left, white(opacity));
            c.text(
                Area::new(a.x + a.w - detail_w - 10.0, a.y, detail_w, a.h),
                detail,
                11.5,
                false,
                Align::Right,
                white(0.7),
            );
        };
        match r {
            Row::Device(d) => {
                let detail = if self.busy.as_ref() == Some(&d.name) {
                    "Connecting..."
                } else if d.connected {
                    "Connected"
                } else if !d.paired {
                    "New"
                } else {
                    "Not connected"
                };
                let icon = if d.audio { glyph::HEADPHONES } else { glyph::BLUETOOTH };
                line(icon, &d.name, detail, d.connected, 1.0);
            }
            Row::Network(n) => {
                let detail = if self.busy.as_ref() == Some(&n.name) {
                    "Connecting..."
                } else if n.connected {
                    "Connected"
                } else if n.known {
                    "Saved"
                } else if n.secured {
                    "Password"
                } else {
                    "Open"
                };
                let icon = match n.signal {
                    0..=25 => glyph::WIFI_1,
                    26..=50 => glyph::WIFI_2,
                    51..=75 => glyph::WIFI_3,
                    _ => glyph::WIFI,
                };
                line(icon, &n.name, detail, n.connected, 1.0);
            }
            Row::Note(t) => c.text(a.inset(8.0), t, 13.0, false, Align::Center, white(0.8)),
            Row::AllowLocation => {
                c.fill(a.inset(3.0), 14.0, white(0.2));
                c.text(a.inset(6.0), "Open location settings", 13.0, true, Align::Center, WHITE);
            }
        }
    }

    fn paint_password(&self, c: &Canvas) {
        let Some((_, typed)) = &self.password else { return };
        let label = Area::new(20.0, 74.0, WIDTH - 40.0, 24.0);
        c.text(label, "Enter the network password", 13.0, false, Align::Left, white(0.85));
        c.fill(FIELD, 14.0, [0.0, 0.0, 0.0, 0.35]);
        c.outline(FIELD, 14.0, 1.0, white(0.35));
        let dots = "\u{2022}".repeat(typed.chars().count().min(30));
        c.text(Area::new(FIELD.x + 14.0, FIELD.y, FIELD.w - 28.0, FIELD.h), &dots, 18.0, false, Align::Left, WHITE);
        let caret = FIELD.x + 15.0 + c.text_width(&dots, 18.0, false);
        c.fill(Area::new(caret.min(FIELD.x + FIELD.w - 14.0), FIELD.y + 11.0, 2.0, 20.0), 1.0, [0.35, 0.72, 1.0, 1.0]);
        let hot = |t: Target| self.hovered == Some(t);
        c.fill(CANCEL, 14.0, white(if hot(Target::Cancel) { 0.28 } else { 0.16 }));
        c.text(CANCEL, "Cancel", 13.5, true, Align::Center, WHITE);
        let ready = self.can_connect();
        let blue = [0.12, 0.5, 1.0, if ready { 1.0 } else { 0.35 }];
        c.fill(CONNECT, 14.0, blue);
        c.text(CONNECT, "Connect", 13.5, true, Align::Center, white(if ready { 1.0 } else { 0.5 }));
    }
}
