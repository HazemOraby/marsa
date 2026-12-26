//! Test of the real dock: the user's own apps, a window that opens, minimizes, covers the
//! dock and closes, the taskbar, and the cost of doing nothing.
use crate::dock::{Dock, FrameStats, TIMER_SELF_TEST, Test};
use crate::report::Report;
use crate::selftest::save_picture;
use anyhow::{Context, Result};
use marsa_core::layout::Rect;
use marsa_platform::apps::{self, Cover};
use marsa_platform::monitor::{Usage, mb};
use marsa_platform::probe::{self, Capture};
use marsa_platform::{taskbar, window::primary_monitor};
use std::process::{Child, Command};
use std::time::Instant;

const RAM_LIMIT_MB: f64 = 50.0;

pub struct DockTest {
    step: u32,
    out: Report,
    app: Option<Child>,
    taskbar_before: bool,
    middle: usize,
    idle: Option<(Instant, Usage, u64)>,
}

impl Drop for DockTest {
    fn drop(&mut self) {
        self.close_app();
    }
}

impl DockTest {
    pub fn new(taskbar_before: bool) -> Self {
        Self { step: 0, out: Report::default(), app: None, taskbar_before, middle: 0, idle: None }
    }

    pub fn start(self, dock: &mut Dock) {
        dock.start_test(self);
        dock.window.set_timer(TIMER_SELF_TEST, 2_500);
    }

    fn close_app(&mut self) {
        if let Some(mut app) = self.app.take() {
            let _ = app.kill();
            let _ = app.wait();
        }
    }

    /// Position of the test app in the dock, and its window.
    fn find_app(&self, dock: &Dock) -> Option<(usize, isize)> {
        let pid = self.app.as_ref()?.id();
        dock.items
            .iter()
            .enumerate()
            .find_map(|(i, item)| item.windows.iter().find(|w| probe::owner_of(**w) == pid).map(|w| (i, *w)))
    }

    fn picture(&self, dock: &Dock, name: &str) -> Result<()> {
        let (x, y) = dock.window.origin();
        let area = Rect { x, y, w: dock.layout.width, h: dock.layout.height };
        save_picture(&Capture::screen(area).context("reading the screen")?, name);
        Ok(())
    }

    fn run_step(&mut self, dock: &mut Dock) -> Result<Option<u32>> {
        let wait = match self.step {
            0 => {
                let pinned = dock.items.iter().filter(|i| i.pinned).count();
                let running = dock.items.iter().filter(|i| !i.windows.is_empty()).count();
                self.out.check(pinned >= 1, format!("Shows {pinned} pinned apps, {running} apps with open windows"));
                for item in &dock.items {
                    let kind = if item.pinned { "pinned" } else { "running" };
                    self.out.note(format!("Icon: {} ({kind}, {} windows)", item.app.name, item.windows.len()));
                }
                self.out.check(taskbar::is_auto_hidden(), "The Windows taskbar is out of the way");
                self.picture(dock, "shot-dock.bmp")?;
                self.middle = dock.items.len() / 2;
                dock.stats = FrameStats::default();
                dock.point_at(Some(dock.layout.center(self.middle) as i32))?;
                1_200
            }
            1 => {
                self.picture(dock, "shot-dock-hover.bmp")?;
                let l = dock.layout;
                let sizes: Vec<f32> = dock.pose.icons.iter().map(|i| i.1 / l.icon_base).collect();
                let largest = sizes[self.middle];
                let falls = sizes[..=self.middle].is_sorted() && sizes[self.middle..].is_sorted_by(|a, b| a >= b);
                let under = (dock.pose.icons[self.middle].0 - l.center(self.middle)).abs() < 3.0;
                let full = dock.style().magnification;
                self.out.check(
                    (largest - full).abs() < 0.05 && falls && under,
                    format!("Icons grow like a wave around the mouse (largest {largest:.2}x)"),
                );
                self.out.check(dock.hovered == Some(self.middle), "The app under the mouse is named");
                if self.middle + 1 < dock.items.len() {
                    let next = self.middle + 1;
                    dock.point_at(Some(l.center(next) as i32))?;
                    let size = dock.pose.icons[next].1 / l.icon_base;
                    self.out.check((size - full).abs() < 0.05, "The wave follows the mouse without delay");
                }
                dock.point_at(None)?;
                1_500
            }
            2 => {
                let s = dock.stats;
                let fps = s.frames as f32 / s.active_seconds.max(0.001);
                let hz = probe::refresh_rate();
                self.out.check(
                    fps >= hz as f32 * 0.9 || !dock.effects.animations_enabled,
                    format!(
                        "The whole row moves at {fps:.0} fps on a {hz} Hz display (slowest frame {:.1} ms)",
                        s.worst_ms
                    ),
                );
                let work = primary_monitor().work;
                let (w, h) = (work.w / 4, work.h / 4);
                let numbers = [work.x + (work.w - w) / 2, work.y + h / 2, w, h, w / 2];
                self.app = Some(
                    Command::new(std::env::current_exe()?)
                        .args(["--test-card", "--as-app"])
                        .args(numbers.map(|n| n.to_string()))
                        .spawn()
                        .context("starting the test app")?,
                );
                2_500
            }
            3 => {
                let found = self.find_app(dock);
                self.out
                    .check(found.is_some_and(|(i, _)| !dock.items[i].pinned), "A newly opened app appears with a dot");
                if let Some((i, window)) = found {
                    apps::activate(window);
                    let front = apps::foreground() == window;
                    self.out.note(format!("Test app in front before the click: {front}"));
                    dock.click(i);
                }
                1_200
            }
            4 => {
                let found = self.find_app(dock);
                let small = found.is_some_and(|(_, w)| apps::is_minimized(w));
                self.out.check(small, "Clicking the active app minimizes it");
                if let Some((i, _)) = found {
                    dock.click(i);
                }
                1_200
            }
            5 => {
                let found = self.find_app(dock);
                self.out.check(found.is_some_and(|(_, w)| !apps::is_minimized(w)), "Clicking again brings it back");
                self.out
                    .check(dock.covered == Cover::Free && !dock.is_hidden(), "The dock stays visible beside a window");
                if let Some((_, w)) = found {
                    let (x, y) = dock.window.origin();
                    let bar = dock.layout.bar.offset(x, y);
                    apps::activate(w);
                    probe::move_window(w, Rect { y: bar.y - bar.h, h: bar.h * 2, ..bar });
                }
                1_500
            }
            6 => {
                let state = dock.covered;
                self.out.check(
                    state == Cover::Window && dock.is_hidden(),
                    format!("The dock slides away when a window covers it ({state:?})"),
                );
                // What the mouse does at the edge of the screen.
                dock.point_at(Some(dock.layout.width / 2))?;
                self.out.check(!dock.is_hidden(), "It comes back when the mouse touches the screen edge");
                dock.point_at(None)?;
                self.close_app();
                2_000
            }
            7 => {
                let mine = std::env::current_exe()?.to_string_lossy().to_lowercase();
                let gone = dock.items.iter().all(|i| i.app.id.exe.as_deref() != Some(mine.as_str()));
                self.out.check(gone, "A closed app disappears from the dock");
                self.idle = Some((Instant::now(), Usage::read(), dock.stats.frames));
                15_000
            }
            _ => {
                if let Some((since, before, frames)) = self.idle {
                    let now = Usage::read();
                    let cpu = 100.0 * (now.cpu_seconds - before.cpu_seconds) / since.elapsed().as_secs_f64();
                    let ram = mb(now.private_working_set);
                    let drawn = dock.stats.frames - frames;
                    // Other programs may open windows meanwhile, which is not idle for a dock.
                    self.out.check(
                        cpu < 0.5,
                        format!("Idle CPU {cpu:.2}% of one core, {drawn} frames drawn in 15 s (limit 0.5%)"),
                    );
                    self.out
                        .check(ram > 0.0 && ram < RAM_LIMIT_MB, format!("RAM {ram:.1} MB (limit {RAM_LIMIT_MB} MB)"));
                }
                taskbar::restore();
                self.out
                    .check(taskbar::is_auto_hidden() == self.taskbar_before, "The Windows taskbar is back as it was");
                self.out.save("Dock self-test", "dock-report.txt")?;
                return Ok(None);
            }
        };
        Ok(Some(wait))
    }
}

impl Test for DockTest {
    fn advance(&mut self, dock: &mut Dock) -> Result<bool> {
        crate::log::line(format_args!("dock test step {}", self.step));
        let next = self.run_step(dock)?;
        self.step += 1;
        if let Some(ms) = next {
            dock.window.set_timer(TIMER_SELF_TEST, ms);
        }
        Ok(next.is_some())
    }
}
