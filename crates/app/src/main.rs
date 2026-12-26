//! The dock. Right-click it for live stats, themes and Quit.
//!
//! --config <folder>   use this folder for config.toml and theme.toml
//! --region            one window for visuals and input instead of two
//! --software          draw icons without the graphics driver, to compare memory
//! --after-crash       wait for a crashed shell to go away first
//! --selftest          measure rendering, clicks and idle cost, write a report and exit
//! --selftest-theme    measure theme.toml hot reload, write a report and exit
//! --selftest-shell    test top bar, Control Center and search, write a report and exit
//! --preview           draw the panels into preview-*.bmp without opening a window
//! --selftest-dock     test the real dock with a window of its own, write a report and exit
#![forbid(unsafe_code)]
#![cfg_attr(windows, windows_subsystem = "windows")]

#[cfg(windows)]
mod center;
#[cfg(windows)]
mod dock;
#[cfg(windows)]
mod docktest;
#[cfg(windows)]
mod edges;
#[cfg(windows)]
mod finder;
#[cfg(windows)]
mod island;
#[cfg(windows)]
mod log;
#[cfg(windows)]
mod menu;
#[cfg(windows)]
mod mission;
#[cfg(windows)]
mod pages;
#[cfg(windows)]
mod popover;
#[cfg(windows)]
mod preview;
#[cfg(windows)]
mod rename;
#[cfg(windows)]
mod report;
#[cfg(windows)]
mod selftest;
#[cfg(windows)]
mod settings;
#[cfg(windows)]
mod shell;
#[cfg(windows)]
mod shelltest;
#[cfg(windows)]
mod sides;
#[cfg(windows)]
mod switcher;
#[cfg(windows)]
mod themetest;
#[cfg(windows)]
mod topbar;

#[cfg(windows)]
fn main() {
    let started = std::time::Instant::now();
    // A windowed program has no console, so without this a crash would be silent.
    std::panic::set_hook(Box::new(move |info| {
        log::line(format_args!("PANIC: {info}"));
        marsa_platform::restore();
        if !restart(started) {
            marsa_platform::probe::error_box(&format!("The dock crashed.\n\n{info}"));
        }
    }));
    log::trim();
    marsa_platform::probe::on_crash(log::line);
    log::line(format_args!("--- start {:?}", std::env::args().skip(1).collect::<Vec<_>>()));
    let result = run();
    marsa_platform::restore();
    log::line(format_args!("finished: {result:?}"));
    if let Err(e) = result {
        if restart(started) {
            std::process::exit(1);
        }
        marsa_platform::probe::error_box(&format!("The dock could not start or had to stop.\n\n{e:#}"));
        std::process::exit(1);
    }
}

/// Starts the shell again after a crash, unless it hardly ran or this is a test.
#[cfg(windows)]
fn restart(started: std::time::Instant) -> bool {
    let args: Vec<String> = std::env::args().skip(1).filter(|a| a != "--after-crash").collect();
    if started.elapsed().as_secs() < 60 || args.iter().any(|a| a.starts_with("--selftest")) {
        return false;
    }
    log::line(format_args!("starting again"));
    std::env::current_exe()
        .and_then(|exe| std::process::Command::new(exe).args(args).arg("--after-crash").spawn())
        .is_ok()
}

/// Runs the shell, and starts it anew inside this program whenever the graphics device is
/// lost. `prepare` gets each new shell and how long it took to come back.
#[cfg(windows)]
fn run_shell(
    mode: marsa_platform::window::InputMode,
    software: bool,
    dir: &std::path::Path,
    mut prepare: impl FnMut(&mut shell::Shell, Option<u128>),
) -> anyhow::Result<()> {
    use anyhow::Context;
    let mut lost: Option<std::time::Instant> = None;
    let mut tries = 0;
    loop {
        let store = marsa_config::Store::open(dir.to_path_buf())
            .with_context(|| format!("opening the config folder {}", dir.display()))?;
        let mut shell = match shell::Shell::new(mode, software, store) {
            Ok(shell) => shell,
            // The new driver may need a few seconds.
            Err(e) if lost.is_some() && tries < 20 => {
                log::line(format_args!("graphics not back yet: {e:#}"));
                tries += 1;
                std::thread::sleep(std::time::Duration::from_millis(500));
                continue;
            }
            Err(e) => return Err(e),
        };
        tries = 0;
        prepare(&mut shell, lost.take().map(|t| t.elapsed().as_millis()));
        if shell.run()? == shell::End::Quit {
            return Ok(());
        }
        lost = Some(std::time::Instant::now());
    }
}

#[cfg(windows)]
fn run() -> anyhow::Result<()> {
    use anyhow::Context;
    use dock::{Dock, Settings};
    use marsa_config::Store;
    use marsa_core::layout::Rect;
    use marsa_core::style::Style;
    use marsa_platform::{event, window::InputMode};
    use marsa_ui::{Compositor, Gpu};
    use std::rc::Rc;

    let args: Vec<String> = std::env::args().skip(1).collect();
    let has = |flag: &str| args.iter().any(|a| a == flag);

    if has("--preview") {
        return preview::run();
    }

    let _ui = event::UiThread::init()?;
    if has("--test-card") {
        let n: Vec<i32> = args.iter().filter_map(|a| a.parse().ok()).collect();
        let &[x, y, w, h, split] = n.as_slice() else { anyhow::bail!("--test-card needs 5 numbers") };
        return Ok(marsa_platform::probe::run_test_card(Rect { x, y, w, h }, split, has("--as-app"))?);
    }

    let mode = if has("--region") { InputMode::Region } else { InputMode::Split };
    let software = has("--software");
    let new_dock = |settings, real| -> anyhow::Result<Dock> {
        let compositor = Compositor::new().context("starting the compositor")?;
        let gpu = Rc::new(Gpu::new(&compositor, software).context("creating the graphics device")?);
        Dock::new(&compositor, gpu, mode, settings, real)
    };
    // Private folders, so the user's own files are never touched.
    let private = |name: &str| std::env::temp_dir().join(format!("shell-{name}-test-{}", std::process::id()));

    if has("--selftest") {
        let base = marsa_config::preset("glass-dark").context("built-in theme is missing")?;
        // Larger than usual so that growth above the bar is unmistakable.
        let mut dock = new_dock(Settings::Fixed(Style { magnification: 2.0, ..base }), false)?;
        let test = selftest::SelfTest::start(&mut dock)?;
        dock.start_test(test);
        return dock.run();
    }
    if has("--selftest-theme") {
        let dir = private("theme");
        std::fs::create_dir_all(&dir)?;
        // The test measures the blur of Windows, which the lens does not use.
        std::fs::write(dir.join("theme.toml"), "extends = \"glass-dark\"")?;
        let mut dock = new_dock(Settings::Live(Store::open(dir.clone())?), false)?;
        let test = themetest::start(&mut dock, dir.clone())?;
        let ran = dock.run();
        drop(dock);
        let tested = test.join().unwrap_or_else(|_| Err(anyhow::anyhow!("the test crashed")));
        let _ = std::fs::remove_dir_all(dir);
        return ran.and(tested);
    }
    if has("--selftest-dock") {
        let dir = private("dock");
        std::fs::create_dir_all(&dir)?;
        std::fs::write(dir.join("config.toml"), "[dock]\nhide = \"smart\"")?;
        let taskbar = marsa_platform::taskbar::is_auto_hidden();
        let mut dock = new_dock(Settings::Live(Store::open(dir.clone())?), true)?;
        docktest::DockTest::new(taskbar).start(&mut dock);
        let ran = dock.run();
        drop(dock);
        let _ = std::fs::remove_dir_all(dir);
        return ran;
    }
    if has("--selftest-shell") {
        let dir = private("shell");
        // The first one only plays losing its graphics device, so everything that follows
        // also proves that the shell recovers from it.
        let ran = run_shell(mode, software, &dir, |shell, back_after| {
            shell.dock.ignore_mouse = true;
            shell.script = Some(match back_after {
                None => Box::new(|shell| {
                    shell.end = Some(shell::End::GraphicsLost);
                    Ok(Some(1_000))
                }),
                Some(ms) => shelltest::script(ms),
            });
            shell.finder.panel.window.set_timer(shell::TIMER_TEST, 3_000);
        });
        let _ = std::fs::remove_dir_all(dir);
        return ran;
    }

    // A shell that crashed needs a moment to disappear.
    let tries = if has("--after-crash") { 20 } else { 1 };
    let claim = |i: i32| {
        std::thread::sleep(std::time::Duration::from_millis(if i > 0 { 250 } else { 0 }));
        event::claim_single_instance()
    };
    if !(0..tries).any(claim) {
        return Ok(());
    }
    marsa_platform::window::close_old_version();
    marsa_platform::system::adopt_old_autostart();
    let chosen = args.iter().position(|a| a == "--config").and_then(|i| args.get(i + 1));
    let dir = match chosen {
        Some(dir) => dir.into(),
        None => config_dir()?,
    };
    run_shell(mode, software, &dir, |shell, back_after| {
        if back_after.is_none()
            && let Err(e) = shell.welcome()
        {
            log::line(format_args!("no welcome: {e:#}"));
        }
    })
}

/// `config` next to the program if it exists (portable use), otherwise the user's profile.
#[cfg(windows)]
fn config_dir() -> anyhow::Result<std::path::PathBuf> {
    let beside = std::env::current_exe()?.with_file_name("config");
    if beside.is_dir() {
        return Ok(beside);
    }
    let base = std::env::var_os("APPDATA").ok_or_else(|| anyhow::anyhow!("APPDATA is not set"))?;
    let base = std::path::PathBuf::from(base);
    let (old, dir) = (base.join("ShellDock"), base.join("Marsa"));
    if old.is_dir() && !dir.exists() {
        let _ = std::fs::rename(&old, &dir);
    }
    Ok(dir)
}

#[cfg(not(windows))]
fn main() {
    eprintln!("This program only runs on Windows 11.");
}
