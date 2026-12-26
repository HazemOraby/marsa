//! Hot corners, and the lower edges of other screens that call the dock over.
use anyhow::Result;
use marsa_config::Corners;
use marsa_core::command::Command;
use marsa_core::layout::Rect;
use marsa_platform::event::Event;
use marsa_platform::popup::Popup;
use marsa_platform::window::MonitorArea;

const TIMER: usize = 1;
/// Passing through a corner is not enough.
const CORNER_MS: u32 = 90;
/// Long enough to tell it from reaching for something at the edge.
const DOCK_MS: u32 = 450;

#[derive(Clone, Copy, Debug, PartialEq)]
pub enum Push {
    Command(Command),
    /// The dock should come to this monitor.
    Dock(isize),
}

struct Edge {
    window: Popup,
    rect: Rect,
    monitor: isize,
    push: Push,
}

#[derive(Default)]
pub struct Edges {
    edges: Vec<Edge>,
    /// What the edges were made for.
    made: Option<(Corners, Vec<MonitorArea>, isize)>,
    /// The mouse is in this one. It works again after the mouse has left.
    inside: Option<isize>,
}

impl Edges {
    /// `home` is the monitor with the dock.
    pub fn place(&mut self, corners: Corners, monitors: &[MonitorArea], home: isize) -> Result<()> {
        let wanted = Some((corners, monitors.to_vec(), home));
        if self.made == wanted {
            return Ok(());
        }
        self.edges.clear();
        for m in monitors {
            let f = m.full;
            let size = (2 * m.dpi as i32 / 96).max(2);
            let (right, bottom) = (f.x + f.w - size, f.y + f.h - size);
            for (corner, x, y) in [
                (corners.top_left, f.x, f.y),
                (corners.top_right, right, f.y),
                (corners.bottom_left, f.x, bottom),
                (corners.bottom_right, right, bottom),
            ] {
                if let Some(command) = corner.command() {
                    self.add(Rect { x, y, w: size, h: size }, m.id, Push::Command(command))?;
                }
            }
            if m.id != home {
                let rect = Rect { x: f.x + f.w / 4, y: f.y + f.h - 2, w: f.w / 2, h: 2 };
                self.add(rect, m.id, Push::Dock(m.id))?;
            }
        }
        self.made = wanted;
        Ok(())
    }

    fn add(&mut self, rect: Rect, monitor: isize, push: Push) -> Result<()> {
        let window = Popup::sensor()?;
        window.show(rect, false);
        self.edges.push(Edge { window, rect, monitor, push });
        Ok(())
    }

    /// In front of the top bar, which covers the upper corners.
    pub fn raise(&self) {
        self.edges.iter().filter(|e| e.window.is_visible()).for_each(|e| e.window.raise());
    }

    /// Games must not trip over a corner.
    pub fn make_way(&self, fullscreen: Option<isize>) {
        for e in &self.edges {
            let show = fullscreen != Some(e.monitor);
            if show != e.window.is_visible() {
                if show { e.window.show(e.rect, false) } else { e.window.hide() }
            }
        }
    }

    pub fn is_for(&self, window: isize) -> bool {
        self.edges.iter().any(|e| e.window.id() == window)
    }

    pub fn handle(&mut self, window: isize, e: Event) -> Option<Push> {
        let edge = self.edges.iter().find(|x| x.window.id() == window)?;
        match e {
            Event::PointerMoved { .. } if self.inside != Some(window) => {
                self.inside = Some(window);
                edge.window.set_timer(TIMER, if matches!(edge.push, Push::Dock(_)) { DOCK_MS } else { CORNER_MS });
            }
            Event::PointerLeft => self.inside = None,
            Event::Timer(TIMER) if self.inside == Some(window) => return Some(edge.push),
            _ => {}
        }
        None
    }

    /// The edge for this command, for the tests.
    pub fn window_of(&self, command: Command) -> Option<isize> {
        self.edges.iter().find(|e| e.push == Push::Command(command)).map(|e| e.window.id())
    }
}
