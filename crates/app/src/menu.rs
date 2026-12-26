//! The glass menu of a dock icon or of the dock itself.
use crate::dock::Place;
use crate::popover::{Accent, Look, Popover, TIMER_HIDE};
use anyhow::Result;
use marsa_core::command::Command;
use marsa_core::layout::Rect;
use marsa_platform::event::Event;
use marsa_ui::canvas::{Align, Area, Canvas, WHITE, glyph, white};
use marsa_ui::{Compositor, Gpu};

pub const WIDTH: f32 = 268.0;
const PADDING: f32 = 7.0;

#[derive(Clone, Debug, PartialEq)]
pub enum Action {
    /// Go to this window.
    Window(isize),
    File(String),
    /// Start the app, or open one more window.
    Launch,
    Pin(bool),
    ShowInFolder(String),
    CloseAll,
    /// Asks first.
    EmptyBin,
    Run(Command),
}

#[derive(Clone, Debug, PartialEq)]
pub enum Row {
    Title(String),
    /// Small print that cannot be clicked.
    Note(String),
    Line,
    Item(Option<char>, String, Action),
}

impl Row {
    fn height(&self) -> f32 {
        match self {
            Self::Title(_) => 26.0,
            Self::Note(_) => 20.0,
            Self::Line => 9.0,
            Self::Item(..) => 28.0,
        }
    }
}

pub fn height(rows: &[Row]) -> f32 {
    rows.iter().map(Row::height).sum::<f32>() + 2.0 * PADDING
}

fn areas(rows: &[Row]) -> impl Iterator<Item = (Area, &Row)> {
    let mut y = PADDING;
    rows.iter().map(move |r| {
        let area = Area::new(PADDING, y, WIDTH - 2.0 * PADDING, r.height());
        y += r.height();
        (area, r)
    })
}

pub fn paint(c: &Canvas, rows: &[Row], selected: Option<usize>, accent: Accent) {
    for (i, (a, row)) in areas(rows).enumerate() {
        let text = Area::new(a.x + 10.0, a.y, a.w - 20.0, a.h);
        match row {
            Row::Title(t) => c.text(text, t, 12.0, true, Align::Left, white(0.62)),
            Row::Note(t) => c.text(text, t, 11.0, false, Align::Left, white(0.55)),
            Row::Line => c.fill(Area::new(a.x + 8.0, a.y + 4.0, a.w - 16.0, 1.0), 0.5, white(0.14)),
            Row::Item(sign, t, _) => {
                let ink = if selected == Some(i) {
                    c.fill(a, 7.0, accent.fill);
                    accent.text
                } else {
                    WHITE
                };
                if let Some(g) = sign {
                    c.glyph((a.x + 17.0, a.y + a.h / 2.0), *g, 12.0, ink);
                }
                c.text(Area::new(a.x + 32.0, a.y, a.w - 42.0, a.h), t, 13.0, false, Align::Left, ink);
            }
        }
    }
}

pub struct Menu {
    pub panel: Popover,
    pub rows: Vec<Row>,
    /// Path of the app it belongs to; `None` for the dock's own menu.
    pub app: Option<String>,
    selected: Option<usize>,
}

impl Menu {
    pub fn new(compositor: &Compositor, look: Look) -> Result<Self> {
        Ok(Self { panel: Popover::new(compositor, look, true, 3)?, rows: vec![], app: None, selected: None })
    }

    /// `anchor` is the middle of the lower edge.
    pub fn open(
        &mut self,
        gpu: &Gpu,
        look: Look,
        screen: Rect,
        anchor: (i32, i32),
        app: Option<String>,
        rows: Vec<Row>,
    ) -> Result<()> {
        let k = look.scale;
        let (w, h) = ((WIDTH * k).ceil() as i32, (height(&rows) * k).ceil() as i32);
        let margin = (8.0 * k) as i32;
        let x = (anchor.0 - w / 2).min(screen.x + screen.w - w - margin).max(screen.x + margin);
        let y = (anchor.1 - h).max(screen.y + margin);
        (self.rows, self.app, self.selected) = (rows, app, None);
        self.panel.prepare(Rect { x, y, w, h }, ((anchor.0 - x) as f32, h as f32), look, look.style.blur.max(9.0))?;
        self.panel.set_glass(gpu, &[(Area::new(0.0, 0.0, WIDTH, height(&self.rows)), 13.0)], 0.5)?;
        self.repaint(gpu)?;
        self.panel.show()
    }

    fn repaint(&mut self, gpu: &Gpu) -> Result<()> {
        let (rows, selected, accent) = (&self.rows, self.selected, self.panel.look.accent);
        self.panel.paint(gpu, |c| paint(c, rows, selected, accent))
    }

    fn row_at(&self, x: i32, y: i32) -> Option<usize> {
        let p = self.panel.point(x, y);
        areas(&self.rows).position(|(a, r)| a.contains(p) && matches!(r, Row::Item(..)))
    }

    fn choose(&mut self, i: Option<usize>) -> Result<Option<Action>> {
        let Some(Row::Item(.., action)) = i.and_then(|i| self.rows.get(i)) else { return Ok(None) };
        let action = action.clone();
        self.panel.close()?;
        Ok(Some(action))
    }

    pub fn handle(&mut self, gpu: &Gpu, e: Event) -> Result<Option<Action>> {
        match e {
            Event::Timer(TIMER_HIDE) => self.panel.finish_closing()?,
            _ if !self.panel.is_open() => {}
            Event::Deactivated | Event::Key { code: 0x1B, .. } => self.panel.close()?,
            Event::Key { code: 0x0D, .. } => return self.choose(self.selected),
            Event::Key { code: code @ (0x26 | 0x28), .. } => {
                let items: Vec<usize> =
                    (0..self.rows.len()).filter(|i| matches!(self.rows[*i], Row::Item(..))).collect();
                let now = self.selected.and_then(|s| items.iter().position(|i| *i == s));
                let next = match (now, code == 0x28) {
                    (None, true) => 0,
                    (None, false) => items.len().saturating_sub(1),
                    (Some(n), down) => (n + if down { 1 } else { items.len() - 1 }) % items.len(),
                };
                self.selected = items.get(next).copied();
                self.repaint(gpu)?;
            }
            Event::PointerMoved { x, y } => {
                let at = self.row_at(x, y);
                if at != self.selected {
                    self.selected = at;
                    self.repaint(gpu)?;
                }
            }
            Event::PointerLeft => {
                self.selected = None;
                self.repaint(gpu)?;
            }
            Event::Click { x, y } => {
                let at = self.row_at(x, y);
                return self.choose(at);
            }
            _ => {}
        }
        Ok(None)
    }
}

/// The newest downloads, or what can be done with the Recycle Bin.
pub fn for_place(place: Place, path: &str, files: Vec<(String, String)>, in_bin: i64) -> Vec<Row> {
    let open = |text: &str| Row::Item(Some(glyph::FOLDER), text.into(), Action::File(path.into()));
    match place {
        Place::Downloads => {
            let mut rows = vec![Row::Title("Downloads".into())];
            if files.is_empty() {
                rows.push(Row::Note("Nothing here yet".into()));
            }
            rows.extend(files.into_iter().map(|(n, p)| Row::Item(Some(glyph::DOCUMENT), n, Action::File(p))));
            rows.extend([Row::Line, open("Open Downloads")]);
            rows
        }
        Place::Bin => {
            let things = match in_bin {
                0 => "Empty".into(),
                1 => "1 item".into(),
                n => format!("{n} items"),
            };
            let mut rows = vec![Row::Title("Recycle Bin".into()), Row::Note(things), Row::Line, open("Open")];
            if in_bin > 0 {
                rows.push(Row::Item(Some(glyph::DELETE), "Empty Recycle Bin\u{2026}".into(), Action::EmptyBin));
            }
            rows
        }
    }
}

/// Everything about one app: its windows, its files, and what can be done with it.
pub struct AppFacts {
    pub name: String,
    pub pinned: bool,
    /// Window, title, whether it is in front, whether it is minimized.
    pub windows: Vec<(isize, String, bool, bool)>,
    pub files: Vec<(String, String)>,
    pub program: Option<String>,
}

pub fn for_app(app: AppFacts) -> Vec<Row> {
    let mut rows = vec![Row::Title(app.name)];
    for (window, title, front, small) in app.windows.iter().take(12) {
        let sign = if *front { Some(glyph::CHECK) } else { small.then_some(glyph::MINIMIZED) };
        rows.push(Row::Item(sign, title.clone(), Action::Window(*window)));
    }
    if !app.files.is_empty() {
        rows.extend([Row::Line, Row::Title("Recent".into())]);
        rows.extend(app.files.into_iter().map(|(n, p)| Row::Item(Some(glyph::DOCUMENT), n, Action::File(p))));
    }
    rows.push(Row::Line);
    let open = !app.windows.is_empty();
    rows.push(Row::Item(Some(glyph::ADD), if open { "New window" } else { "Open" }.into(), Action::Launch));
    let pin = if app.pinned { "Remove from dock" } else { "Keep in dock" };
    let sign = if app.pinned { glyph::UNPIN } else { glyph::PIN };
    rows.push(Row::Item(Some(sign), pin.into(), Action::Pin(!app.pinned)));
    if let Some(p) = app.program {
        rows.push(Row::Item(Some(glyph::FOLDER), "Show in File Explorer".into(), Action::ShowInFolder(p)));
    }
    if open {
        let n = app.windows.len();
        let text = if n > 1 { format!("Close all {n} windows") } else { "Close window".into() };
        rows.extend([Row::Line, Row::Item(Some(glyph::CLOSE), text, Action::CloseAll)]);
    }
    rows
}
