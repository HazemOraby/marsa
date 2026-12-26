//! Step 1.1 test: edits a private copy of the config files from another thread, as an
//! editor would, and judges the result only by what appears on the screen.
use crate::dock::Dock;
use crate::log;
use crate::report::Report;
use crate::selftest::{Card, edge_spread, save_picture};
use anyhow::{Context, Result};
use marsa_core::layout::Rect;
use marsa_platform::event::Notifier;
use marsa_platform::monitor::{Usage, mb};
use marsa_platform::probe::Capture;
use std::fs;
use std::path::PathBuf;
use std::sync::Arc;
use std::sync::atomic::{AtomicU32, Ordering};
use std::thread::{JoinHandle, sleep, spawn};
use std::time::{Duration, Instant};

const LIMIT_MS: u128 = 200;
const RAM_LIMIT_MB: f64 = 35.0;

pub fn start(dock: &mut Dock, dir: PathBuf) -> Result<JoinHandle<Result<()>>> {
    dock.ignore_mouse = true;
    let (x, y) = dock.window.origin();
    let l = &dock.layout;
    let test = ThemeTest {
        card: Card::show(dock)?,
        dir,
        scale: l.scale,
        left: x,
        width: l.width,
        bottom: y + l.bar_bottom(),
        out: Report::default(),
        ui: dock.window.notifier(),
        applied: dock.applied.clone(),
    };
    Ok(spawn(move || {
        // Whatever happens, the dock must not be left running.
        let ui = test.ui;
        let result = test.run();
        ui.quit();
        result
    }))
}

struct ThemeTest {
    card: Card,
    dir: PathBuf,
    scale: f32,
    left: i32,
    width: i32,
    bottom: i32,
    out: Report,
    ui: Notifier,
    applied: Arc<AtomicU32>,
}

fn solid([r, g, b]: [u8; 3]) -> String {
    format!("[material]\ntint = \"#{r:02X}{g:02X}{b:02X}\"\ntint_opacity = 1\n")
}

fn close(a: [u8; 3], b: [u8; 3]) -> bool {
    a.iter().zip(b).all(|(a, b)| a.abs_diff(b) <= 6)
}

fn pause(ms: u64) {
    sleep(Duration::from_millis(ms));
}

impl ThemeTest {
    fn px(&self, v: f32) -> i32 {
        (v * self.scale).round() as i32
    }

    fn pixel(&self, x: i32, above_bottom: f32) -> Result<[u8; 3]> {
        let rect = Rect { x, y: self.bottom - self.px(above_bottom), w: 1, h: 1 };
        Ok(Capture::screen(rect).context("reading the screen")?.rgb(0, 0))
    }

    /// Colour of the glass, on the white side of the card.
    fn glass(&self) -> Result<[u8; 3]> {
        self.pixel(self.left + self.width - self.px(24.0), 32.0)
    }

    fn border_is_red(&self) -> Result<bool> {
        let [r, g, b] = self.pixel(self.left + self.px(1.0), 32.0)?;
        Ok(r > 200 && g < 130 && b < 130)
    }

    fn theme(&self, text: &str) -> Result<()> {
        fs::write(self.dir.join("theme.toml"), text).context("writing theme.toml")
    }

    /// Milliseconds from now until the glass has this colour.
    fn wait_for(&self, color: [u8; 3]) -> Result<Option<u128>> {
        let start = Instant::now();
        while start.elapsed() < Duration::from_secs(3) {
            if close(self.glass()?, color) {
                return Ok(Some(start.elapsed().as_millis()));
            }
            pause(2);
        }
        Ok(None)
    }

    fn picture(&self, name: &str) -> Result<()> {
        let h = self.px(140.0);
        let area = Rect { x: self.left - self.px(20.0), y: self.bottom - h, w: self.width + self.px(40.0), h };
        save_picture(&Capture::screen(area)?, name);
        Ok(())
    }

    fn spread(&self) -> Result<f32> {
        let rect = Rect { x: self.left, y: self.bottom - self.px(32.0), w: self.width, h: 1 };
        Ok(edge_spread(&Capture::screen(rect)?, self.scale, self.width, 0))
    }

    fn run(mut self) -> Result<()> {
        pause(2_000);
        log::line(format_args!("theme test: speed"));
        self.speed()?;
        log::line(format_args!("theme test: errors"));
        self.errors()?;
        log::line(format_args!("theme test: ways_of_saving"));
        self.ways_of_saving()?;
        log::line(format_args!("theme test: looks"));
        self.looks()?;
        log::line(format_args!("theme test: memory"));
        self.memory()?;
        self.out.note(format!("Scaling: {:.0}%", self.scale * 100.0));
        drop(self.card);
        self.out.save("Step 1.1 self-test", "step-1.1-report.txt")
    }

    fn speed(&mut self) -> Result<()> {
        let mut times = vec![];
        for i in 0..12u8 {
            let color = [40 + i * 15, 220 - i * 15, 90];
            self.theme(&solid(color))?;
            times.push(self.wait_for(color)?);
            pause(150);
        }
        let missed = times.iter().filter(|t| t.is_none()).count();
        let mut ms: Vec<u128> = times.into_iter().flatten().collect();
        ms.sort();
        let (median, worst) = (ms.get(ms.len() / 2).copied().unwrap_or(0), ms.last().copied().unwrap_or(0));
        self.out.check(
            missed == 0 && worst < LIMIT_MS,
            format!("Saved changes appear quickly: median {median} ms, slowest {worst} ms, {missed} missed (limit {LIMIT_MS} ms)"),
        );
        Ok(())
    }

    fn errors(&mut self) -> Result<()> {
        let good = [30, 90, 200];
        self.theme(&solid(good))?;
        self.wait_for(good)?;
        let calm = !self.border_is_red()?;
        for (what, text) in [
            ("a typing mistake", "[material\ntint = \"#FF0000\""),
            ("an impossible value", "[material]\ntint = \"#FF0000\"\ntint_opacity = 7"),
            ("an unknown setting", "[material]\ntint = \"#FF0000\"\ntransparancy = 1"),
        ] {
            self.theme(text)?;
            pause(500);
            let kept = close(self.glass()?, good);
            let marked = self.border_is_red()?;
            self.out.check(kept && marked, format!("Keeps the last good look and turns the border red after {what}"));
        }
        let fixed = [200, 120, 30];
        self.theme(&solid(fixed))?;
        let back = self.wait_for(fixed)?.is_some();
        self.out.check(calm && back && !self.border_is_red()?, "Recovers by itself once the file is fixed");
        Ok(())
    }

    fn ways_of_saving(&mut self) -> Result<()> {
        let color = [120, 40, 160];
        let temp = self.dir.join("theme.toml.tmp");
        fs::write(&temp, solid(color))?;
        fs::rename(&temp, self.dir.join("theme.toml"))?;
        let seen = self.wait_for(color)?.is_some();
        self.out.check(seen, "Works with editors that replace the file");

        let last = [20, 170, 170];
        for i in 0..30u8 {
            self.theme(&solid([i * 8, 0, 0]))?;
            pause(5);
        }
        self.theme(&solid(last))?;
        let seen = self.wait_for(last)?.is_some();
        pause(400);
        self.out.check(seen && close(self.glass()?, last), "After 30 rapid saves the last one wins");
        Ok(())
    }

    fn looks(&mut self) -> Result<()> {
        for (preset, color) in [
            ("clear-glass", [0x0A, 0x14, 0x20]),
            ("frosted-light", [0xF6, 0xF6, 0xF8]),
            ("minimal", [0, 0, 0]),
            ("glass-dark", [0x1C, 0x1C, 0x1E]),
        ] {
            self.theme(&format!("extends = \"{preset}\"\n[material]\ntint_opacity = 1\nshine = 0"))?;
            let ok = self.wait_for(color)?.is_some();
            self.out.check(ok, format!("Theme \"{preset}\" applies"));
        }

        let color = [150, 60, 60];
        let above = |t: &Self| t.pixel(t.left + t.width - t.px(40.0), 100.0);
        self.theme(&format!("{}[dock]\nicon_size = 96", solid(color)))?;
        pause(400);
        let grew = close(above(self)?, color);
        self.theme(&solid(color))?;
        pause(400);
        self.out.check(grew && !close(above(self)?, color), "Changing sizes resizes the dock and back");

        self.theme("[material]\nblur = 0")?;
        pause(500);
        let plain = self.spread()?;
        self.picture("shot-blur-0.bmp")?;
        self.theme("[material]\nblur = 20")?;
        pause(800);
        let blurred = self.spread()?;
        self.picture("shot-blur-20.bmp")?;
        if plain > 0.0 {
            self.out.check(
                blurred >= plain * 1.4,
                format!("Extra blur works: edge spread {plain:.0} px without, {blurred:.0} px with blur = 20"),
            );
        } else {
            self.out.note("Blur check skipped, because Windows turned transparency off (energy saver?).".into());
        }

        fs::write(self.dir.join("config.toml"), "[effects]\ntransparency = \"off\"")?;
        let ok = self.wait_for([0x1C, 0x1C, 0x1E])?.is_some();
        fs::write(self.dir.join("config.toml"), "")?;
        pause(600);
        // Without transparency there is nothing to come back to.
        let back = plain == 0.0 || !close(self.glass()?, [0x1C, 0x1C, 0x1E]);
        self.out.check(ok && back, "config.toml can turn transparency off and on");
        Ok(())
    }

    fn memory(&mut self) -> Result<()> {
        // Returns how many of the changes really reached the dock.
        let flip = |n: u32| -> Result<u32> {
            let first = self.applied.load(Ordering::Acquire);
            for i in 0..n {
                let (blur, size) = ([0, 12][i as usize % 2], [40, 48, 64][i as usize % 3]);
                self.theme(&format!("[material]\nblur = {blur}\n[dock]\nicon_size = {size}"))?;
                let (seen, start) = (self.applied.load(Ordering::Acquire), Instant::now());
                while self.applied.load(Ordering::Acquire) == seen && start.elapsed() < Duration::from_secs(1) {
                    pause(5);
                }
            }
            Ok(self.applied.load(Ordering::Acquire) - first)
        };
        let settled = || {
            pause(1_500);
            mb(Usage::read().private_commit)
        };
        // The first changes load code and fill caches; only growth after that is a leak.
        flip(40)?;
        let before = settled();
        let applied = flip(200)?;
        let growth = settled() - before;
        self.out.check(
            growth < 2.0 && applied >= 195,
            format!("No memory leak: {growth:+.1} MB after {applied} applied theme changes (limit +2 MB, needs 195)"),
        );

        for (preset, name) in [("glass-dark", "Glass Dark"), ("frosted-light", "Frosted Light with extra blur")] {
            self.theme(&format!("extends = \"{preset}\""))?;
            pause(3_000);
            let (start, cpu) = (Instant::now(), Usage::read().cpu_seconds);
            pause(12_000);
            let now = Usage::read();
            let percent = 100.0 * (now.cpu_seconds - cpu) / start.elapsed().as_secs_f64();
            let ram = mb(now.private_working_set);
            // One 15.6 ms tick of the CPU clock over 12 s reads as 0.13%.
            self.out.check(
                ram > 0.0 && ram < RAM_LIMIT_MB && percent <= 0.15,
                format!("Idle with {name}: {ram:.1} MB RAM (limit {RAM_LIMIT_MB}), {percent:.2}% CPU"),
            );
        }
        Ok(())
    }
}
