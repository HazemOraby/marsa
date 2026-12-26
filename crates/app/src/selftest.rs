//! Measures the step 1.0 pass criteria on the real desktop.
use crate::dock::{Dock, FrameStats, TIMER_SELF_TEST, Test};
use crate::log;
use crate::report::Report;
use anyhow::{Context, Result};
use marsa_core::layout::Rect;
use marsa_platform::adaptive::windows_build;
use marsa_platform::monitor::{Usage, mb};
use marsa_platform::probe::{self, Capture};
use std::process::{Child, Command};
use std::time::Instant;

const RAM_LIMIT_MB: f64 = 35.0;
const IDLE_MS: u32 = 20_000;
/// Windows counts CPU time in 15.6 ms steps, so one step over the idle period is noise.
const IDLE_CPU_LIMIT_PERCENT: f64 = 0.1;
const MIN_BUILD: u32 = 22_631;

enum Step {
    AtRest,
    Hovered,
    Released,
    Idle { since: Instant, usage: Usage, frames: u64 },
}

pub struct SelfTest {
    step: Step,
    card: Card,
    out: Report,
}

/// The black/white window behind the dock; closed even if the test fails part-way.
pub struct Card(Child);

impl Card {
    pub fn show(dock: &Dock) -> Result<Self> {
        let (x, y) = dock.window.origin();
        let l = &dock.layout;
        let pad = dp(dock, 80.0);
        // The black/white edge sits a quarter of the way along the bar, clear of the icon.
        let split = pad + l.bar.w / 4;
        let numbers = [x - pad, y - pad, l.width + 2 * pad, l.height + 2 * pad, split];
        let child = Command::new(std::env::current_exe()?)
            .arg("--test-card")
            .args(numbers.map(|n| n.to_string()))
            .spawn()
            .context("starting the test card")?;
        Ok(Self(child))
    }
}

impl Drop for Card {
    fn drop(&mut self) {
        let _ = self.0.kill();
        let _ = self.0.wait();
    }
}

impl SelfTest {
    pub fn start(dock: &mut Dock) -> Result<Self> {
        let card = Card::show(dock)?;
        dock.window.set_timer(TIMER_SELF_TEST, 2_000);
        Ok(Self { step: Step::AtRest, card, out: Report::default() })
    }

    fn check(&mut self, ok: bool, text: impl Into<String>) {
        self.out.check(ok, text);
    }
}

impl Test for SelfTest {
    fn advance(&mut self, dock: &mut Dock) -> Result<bool> {
        let name = match self.step {
            Step::AtRest => "at rest",
            Step::Hovered => "hovered",
            Step::Released => "released",
            Step::Idle { .. } => "idle",
        };
        log::line(format_args!("self-test step: {name}"));
        match self.step {
            Step::AtRest => {
                self.check_backdrop(dock)?;
                self.check_clicks(dock, false);
                dock.stats = FrameStats::default();
                dock.point_at(Some(dock.layout.center(0) as i32))?;
                self.step = Step::Hovered;
                dock.window.set_timer(TIMER_SELF_TEST, 1_500);
            }
            Step::Hovered => {
                self.check_growth(dock)?;
                self.check_clicks(dock, true);
                dock.point_at(None)?;
                self.step = Step::Released;
                dock.window.set_timer(TIMER_SELF_TEST, 3_000);
            }
            Step::Released => {
                self.check_smoothness(dock);
                self.step = Step::Idle { since: Instant::now(), usage: Usage::read(), frames: dock.stats.frames };
                dock.window.set_timer(TIMER_SELF_TEST, IDLE_MS);
            }
            Step::Idle { since, usage, frames } => {
                self.check_idle(dock, since, usage, frames);
                self.report(dock)?;
                return Ok(false);
            }
        }
        Ok(true)
    }
}

impl SelfTest {
    fn check_backdrop(&mut self, dock: &Dock) -> Result<()> {
        let focused = probe::foreground_owner();
        self.check(focused != std::process::id(), "Dock does not hold keyboard focus");
        if focused != self.card.0.id() {
            self.out.note("Another window took focus during the test; run it again if a check failed.".into());
        }

        let l = dock.layout;
        let shot = capture_dock(dock)?;
        let row = l.bar.y + l.bar.h / 2;
        let dark = shot.luma(dp(dock, 16.0), row);
        let light = shot.luma(l.bar.w - dp(dock, 16.0), row);
        let contrast = light - dark;
        self.out.note(format!("Bar brightness: {dark:.0} over black, {light:.0} over white"));
        save_picture(&shot, "shot-rest.bmp");
        if !dock.effects.frosted() {
            self.out.note(format!(
                "Blur checks skipped, because Windows is asking for solid colours ({:?}).",
                dock.effects
            ));
        } else {
            self.check(
                contrast > 12.0,
                format!("Bar is see-through while unfocused (contrast {contrast:.0}, needs > 12)"),
            );

            // A sharp edge behind the bar must be smeared over many pixels.
            let (low, high) = (dark + contrast * 0.15, light - contrast * 0.15);
            let smeared =
                (dp(dock, 16.0)..dp(dock, 130.0)).filter(|&x| (low..high).contains(&shot.luma(x, row))).count() as f32
                    / l.scale;
            self.check(
                contrast > 12.0 && smeared >= 12.0,
                format!("Background is blurred (edge spread over {smeared:.0} px, needs >= 12)"),
            );
        }

        let (left, right) = (shot.luma(dp(dock, 6.0), 4), shot.luma(l.width - dp(dock, 6.0), 4));
        self.check(
            left < 30.0 && right > 225.0,
            format!("Area above the bar is fully transparent (black reads {left:.0}, white reads {right:.0})"),
        );
        let corner = shot.luma(l.bar.w - 2, l.bar.y + 1);
        self.check(corner > 225.0, format!("Rounded corners are cut out (white reads {corner:.0})"));
        Ok(())
    }

    fn check_clicks(&mut self, dock: &Dock, hovered: bool) {
        let me = std::process::id();
        let (ox, oy) = dock.window.origin();
        let l = dock.layout;
        let ours = |x: i32, y: i32| probe::click_owner(ox + x, oy + y) == me;
        let state = if hovered { "icon grown" } else { "at rest" };
        let above = l.bar.y - dp(dock, 12.0);

        let bar = ours(dp(dock, 40.0), l.bar.y + l.bar.h / 2);
        self.check(bar, format!("Bar receives clicks ({state})"));
        let corners = !ours(dp(dock, 6.0), 4) && !ours(l.width - dp(dock, 6.0), 4) && !ours(dp(dock, 40.0), above);
        self.check(corners, format!("Clicks pass through the empty area ({state})"));
        let icon = ours(l.center(0) as i32, above);
        if hovered {
            self.check(icon, "Part of the icon above the bar receives clicks");
        } else {
            self.check(!icon, "Space above the resting icon lets clicks through");
        }
    }

    fn check_growth(&mut self, dock: &Dock) -> Result<()> {
        let l = dock.layout;
        let shot = capture_dock(dock)?;
        let cx = l.center(0) as i32;
        let half = dp(dock, 10.0);
        let mut drawn = 0;
        let mut total = 0;
        for y in l.bar.y - dp(dock, 16.0)..l.bar.y - dp(dock, 4.0) {
            for x in cx - half..cx + half {
                total += 1;
                drawn += (shot.luma(x, y) < 240.0) as i32;
            }
        }
        let percent = 100 * drawn / total.max(1);
        self.check(percent > 50, format!("Icon grows above the bar without being cut off ({percent}% covered)"));
        Ok(())
    }

    fn check_smoothness(&mut self, dock: &Dock) {
        if !dock.effects.animations_enabled {
            self.out.note("Animations are turned off in Windows, so smoothness was not measured.".into());
            return;
        }
        let s = dock.stats;
        let fps = s.frames as f32 / s.active_seconds.max(0.001);
        let hz = probe::refresh_rate();
        self.check(
            s.frames > 0 && fps >= hz as f32 * 0.9,
            format!("Animation keeps up: {fps:.0} fps on a {hz} Hz display (slowest frame {:.1} ms)", s.worst_ms),
        );
    }

    fn check_idle(&mut self, dock: &Dock, since: Instant, before: Usage, frames: u64) {
        let now = Usage::read();
        let seconds = since.elapsed().as_secs_f64();
        let cpu = 100.0 * (now.cpu_seconds - before.cpu_seconds) / seconds;
        let ram = mb(now.private_working_set);
        let drawn = dock.stats.frames - frames;
        self.check(drawn == 0, format!("No frames drawn while idle ({drawn} in {seconds:.0} s)"));
        self.check(
            cpu <= IDLE_CPU_LIMIT_PERCENT,
            format!("Idle CPU {cpu:.2}% of one core (limit {IDLE_CPU_LIMIT_PERCENT}%)"),
        );
        self.check(ram > 0.0 && ram < RAM_LIMIT_MB, format!("Idle RAM {ram:.1} MB (limit {RAM_LIMIT_MB} MB)"));
        self.out.note(format!("Committed private memory: {:.1} MB", mb(now.private_commit)));
    }

    fn report(&mut self, dock: &Dock) -> Result<()> {
        let build = windows_build();
        self.check(build >= MIN_BUILD, format!("Windows build {build} (needs {MIN_BUILD}, version 23H2, or newer)"));

        self.out.note(format!("Input strategy: {:?}", dock.mode));
        self.out.note(format!("Graphics: {}", dock.gpu.adapter));
        self.out.note(format!("Scaling: {:.0}%", dock.layout.scale * 100.0));
        self.out.note(format!("{:?}", dock.effects));
        self.out.save("Step 1.0 self-test", "step-1.0-report.txt")
    }
}

/// Converts a size at 100% scaling to physical pixels.
fn dp(dock: &Dock, v: f32) -> i32 {
    (v * dock.layout.scale).round() as i32
}

fn capture_dock(dock: &Dock) -> Result<Capture> {
    let (x, y) = dock.window.origin();
    let whole = Rect { x: 0, y: 0, w: dock.layout.width, h: dock.layout.height };
    Capture::screen(whole.offset(x, y)).context("reading the screen")
}

/// Width, at 100% scaling, over which the test card's edge fades from dark to light.
pub fn edge_spread(shot: &Capture, scale: f32, bar_width: i32, row: i32) -> f32 {
    let px = |v: f32| (v * scale).round() as i32;
    let (dark, light) = (shot.luma(px(16.0), row), shot.luma(bar_width - px(16.0), row));
    let margin = (light - dark) * 0.15;
    let fading = |&x: &i32| (dark + margin..light - margin).contains(&shot.luma(x, row));
    (px(16.0)..px(130.0)).filter(fading).count() as f32 / scale
}

/// Keeps what the test saw, to explain a failure. Not essential, so errors are ignored.
pub fn save_picture(shot: &Capture, name: &str) {
    if let Ok(exe) = std::env::current_exe() {
        let _ = shot.save_bmp(&exe.with_file_name(name));
    }
}
