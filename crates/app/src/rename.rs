//! The small panel for changing the signature beside the dock.
use crate::popover::{Accent, Look, Popover, TIMER_HIDE};
use anyhow::Result;
use marsa_core::layout::Rect;
use marsa_platform::event::Event;
use marsa_platform::system;
use marsa_ui::canvas::{Align, Area, Canvas, Font, WHITE, white};
use marsa_ui::{Compositor, Gpu};

pub const SIZE: (f32, f32) = (300.0, 112.0);
/// More would not fit beside the dock.
const MOST: usize = 24;

pub fn paint(c: &Canvas, text: &str, accent: Accent) {
    let (w, h) = SIZE;
    c.text(Area::new(18.0, 10.0, w - 36.0, 20.0), "Your signature", 12.0, true, Align::Left, white(0.7));
    c.fill(Area::new(12.0, 34.0, w - 24.0, 44.0), 10.0, white(0.12));
    let field = Area::new(22.0, 34.0, w - 44.0, 44.0);
    let mut shown = text;
    while c.width_in(Font::Script, shown, 22.0) > field.w - 6.0 {
        shown = &shown[shown.chars().next().map_or(0, char::len_utf8)..];
    }
    if text.is_empty() {
        c.text(field, "Empty uses your Windows name", 13.0, false, Align::Left, white(0.5));
    } else {
        c.write_in(Font::Script, field, shown, 22.0, Align::Left, WHITE);
    }
    let caret = c.width_in(Font::Script, shown, 22.0);
    c.fill(Area::new(field.x + caret + 1.0, 44.0, 2.0, 24.0), 1.0, accent.fill);
    c.text(
        Area::new(18.0, h - 28.0, w - 36.0, 18.0),
        "Enter saves, Esc cancels",
        11.0,
        false,
        Align::Left,
        white(0.55),
    );
}

pub struct Rename {
    pub panel: Popover,
    pub text: String,
}

impl Rename {
    pub fn new(compositor: &Compositor, look: Look) -> Result<Self> {
        Ok(Self { panel: Popover::new(compositor, look, true, 3)?, text: String::new() })
    }

    /// `beside`: the signature, or the bar of the dock if there is none.
    pub fn open(&mut self, gpu: &Gpu, look: Look, screen: Rect, beside: Rect, text: String) -> Result<()> {
        let k = look.scale;
        let (w, h) = ((SIZE.0 * k).ceil() as i32, (SIZE.1 * k).ceil() as i32);
        let margin = (10.0 * k) as i32;
        let x = (beside.x + beside.w - w).min(screen.x + screen.w - w - margin).max(screen.x + margin);
        let rect = Rect { x, y: beside.y - h - 2 * margin, w, h };
        self.text = text;
        self.panel.prepare(rect, (w as f32 * 0.8, h as f32), look, look.style.blur.max(9.0))?;
        self.panel.set_glass(gpu, &[(Area::new(0.0, 0.0, SIZE.0, SIZE.1), 18.0)], 0.5)?;
        self.repaint(gpu)?;
        self.panel.show()
    }

    fn repaint(&mut self, gpu: &Gpu) -> Result<()> {
        let (text, accent) = (&self.text, self.panel.look.accent);
        self.panel.paint(gpu, |c| paint(c, text, accent))
    }

    fn add(&mut self, text: &str) {
        let room = MOST.saturating_sub(self.text.chars().count());
        self.text.extend(text.chars().filter(|c| !c.is_control()).take(room));
    }

    /// Returns the new signature once it is decided.
    pub fn handle(&mut self, gpu: &Gpu, e: Event) -> Result<Option<String>> {
        match e {
            Event::Timer(TIMER_HIDE) => self.panel.finish_closing()?,
            _ if !self.panel.is_open() => {}
            Event::Deactivated | Event::Key { code: 0x1B, .. } => self.panel.close()?,
            Event::Key { code: 0x0D, .. } => {
                self.panel.close()?;
                return Ok(Some(self.text.trim().to_string()));
            }
            Event::Key { code: 0x08, ctrl } => {
                if ctrl {
                    self.text.clear();
                } else {
                    self.text.pop();
                }
                self.repaint(gpu)?;
            }
            // Ctrl+V
            Event::Key { code: 0x56, ctrl: true } => {
                self.add(&system::clipboard_text(self.panel.window.id()).unwrap_or_default());
                self.repaint(gpu)?;
            }
            Event::Text(c) => {
                self.add(&c.to_string());
                self.repaint(gpu)?;
            }
            _ => {}
        }
        Ok(None)
    }
}
