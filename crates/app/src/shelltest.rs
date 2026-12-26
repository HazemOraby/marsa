//! Test of the whole shell. Buttons and sliders are really used: the test clicks them,
//! asks Windows whether the setting changed, and puts it back. Only Wi-Fi is never
//! switched off, because that would cut the user's connection.
use crate::center::{Part, State, center_of, slider_point};
use crate::dock::Place;
use crate::finder;
use crate::island::Face;
use crate::menu::{self, Action};
use crate::report::Report;
use crate::selftest::save_picture;
use crate::settings::{Key, Page};
use crate::shell::{Script, Shell};
use anyhow::{Context, Result};
use marsa_core::command::Command;
use marsa_core::layout::Rect;
use marsa_core::search::Hit;
use marsa_core::style::Rgb;
use marsa_core::zones::{self, Column, Row, Share, Side};
use marsa_platform::apps;
use marsa_platform::audio::Speakers;
use marsa_platform::bluetooth;
use marsa_platform::event::{Event, SwitchKey};
use marsa_platform::monitor::{Usage, mb};
use marsa_platform::probe::Capture;
use marsa_platform::system;
use marsa_platform::window::{monitors, primary_monitor};
use marsa_platform::worker::Job;
use marsa_platform::{files, tile};
use std::time::Instant;

const RAM_LIMIT_MB: f64 = 80.0;

fn picture(r: Rect, name: &str) -> Result<()> {
    save_picture(&Capture::screen(r).context("reading the screen")?, name);
    Ok(())
}

fn type_text(shell: &mut Shell, text: &str) -> Result<()> {
    while !shell.finder.text.is_empty() {
        shell.finder.handle(&shell.gpu, &shell.worker, Event::Key { code: 0x08, ctrl: false })?;
    }
    for c in text.chars() {
        shell.finder.handle(&shell.gpu, &shell.worker, Event::Text(c))?;
    }
    Ok(())
}

const ESCAPE: Event = Event::Key { code: 0x1B, ctrl: false };

/// Presses and releases the mouse at a point of Control Center (100% scaling).
fn click(shell: &mut Shell, (x, y): (f32, f32)) -> Result<()> {
    let k = shell.center.panel.look.scale;
    let (x, y) = ((x * k) as i32, (y * k) as i32);
    for e in [Event::Press { x, y }, Event::Click { x, y }] {
        if let Some(command) = shell.center.handle(&shell.gpu, &shell.worker, e)? {
            shell.execute(command)?;
        }
    }
    Ok(())
}

/// Clicks a control of the settings window.
fn press(shell: &mut Shell, key: Key, part: usize) -> Result<()> {
    let window = shell.settings.panel.window.id();
    let (x, y) = shell.settings.point_of(key, part).context("no such setting")?;
    for e in [Event::Press { x, y }, Event::Click { x, y }] {
        shell.route(window, e)?;
    }
    Ok(())
}

/// Drags a dock icon to the place of another one.
fn drag(shell: &mut Shell, from: usize, to: usize) -> Result<()> {
    let at = |s: &Shell, i: usize| s.dock.layout.center(i) as i32;
    let (a, b) = (at(shell, from), at(shell, to));
    shell.dock.ignore_mouse = false;
    shell.dock.point_at(None)?;
    for e in [
        Event::Press { x: a, y: 0 },
        Event::PointerMoved { x: (a + b) / 2, y: 0 },
        Event::PointerMoved { x: b, y: 0 },
        Event::Click { x: b, y: 0 },
        Event::PointerLeft,
    ] {
        shell.dock.handle(e)?;
    }
    shell.dock.ignore_mouse = true;
    // The next drag must not grab an icon that is still gliding.
    shell.dock.settle_now()
}

/// A window of a program of our own, closed at the latest when the test ends.
struct TestApp(std::process::Child);

impl Drop for TestApp {
    fn drop(&mut self) {
        let _ = self.0.kill();
        let _ = self.0.wait();
    }
}

fn near(a: Rect, b: Rect) -> bool {
    [(a.x, b.x), (a.y, b.y), (a.w, b.w), (a.h, b.h)].iter().all(|(a, b)| (a - b).abs() <= 3)
}

/// `back_after`: how long the shell took to start again after losing its graphics device.
pub fn script(back_after: u128) -> Script {
    let mut step = 0;
    let mut out = Report::default();
    let mut idle = None;
    let mut before = State::default();
    let mut before_dark = false;
    let mut front = 0;
    let mut chosen = None;
    let mut app: Option<TestApp> = None;
    let mut card = None;
    let mut crowd: Vec<TestApp> = vec![];
    let mut close_at = (0, 0);
    let mut moved = std::path::PathBuf::new();
    let mut card_at = Rect::default();
    Box::new(move |shell| {
        crate::log::line(format_args!("shell test step {step}"));
        step += 1;
        let area = primary_monitor();
        let k = area.dpi as f32 / 96.0;
        let (full, work) = (area.full, area.work);
        let wait = match step - 1 {
            0 => {
                out.check(
                    back_after < 6_000,
                    format!("Comes back by itself {back_after} ms after losing the graphics device"),
                );
                let screens = monitors();
                out.check(
                    shell.topbars.len() == screens.len(),
                    format!("{} monitor(s), each with a top bar", screens.len()),
                );
                use marsa_platform::cursor;
                out.check(cursor::is_changed() && cursor::is_ours(), "The pointer is ours");
                cursor::reset_like_windows();
                out.check(!cursor::is_ours(), "We notice when Windows brings its own pointer back");
                let bar = shell.topbars.first().map(|b| &b.1).map(|b| (b.rect, b.state.clone(), b.zones.len()));
                out.check(
                    bar.as_ref().is_some_and(|b| b.0.y == full.y && b.0.w == full.w && b.2 == 3),
                    "Top bar spans the screen with its buttons",
                );
                if let Some((r, s, _)) = &bar {
                    out.check(!s.time.is_empty() && !s.date.is_empty(), format!("Clock shows {} {}", s.date, s.time));
                    out.note(format!("Active app: \"{}\", battery {:?}, online {}", s.app, s.battery, s.online));
                    picture(Rect { h: r.h * 2, ..*r }, "shot-topbar.bmp")?;
                }
                let (above, below) = (work.y - full.y, full.y + full.h - work.y - work.h);
                out.check(
                    above > 0 && below > shell.dock.layout.bar.h,
                    format!("Maximized windows leave room: {above} px above, {below} px for the dock"),
                );
                out.check(!shell.dock.is_hidden(), "The dock stays visible");
                out.check(!marsa_platform::taskbar::is_visible(), "The taskbar of Windows is gone");
                let (x, y) = shell.dock.window.origin();
                let l = shell.dock.layout;
                picture(Rect { x, y, w: l.width, h: l.height }, "shot-dock-new.bmp")?;
                out.check(shell.hotkey_works, "Search hotkey is free and registered");
                let start = Instant::now();
                shell.execute(Command::ControlCenter)?;
                let ms = start.elapsed().as_millis();
                out.check(
                    shell.center.panel.is_open() && ms < 250,
                    format!("Control Center opens in {ms} ms (limit 250)"),
                );
                3_500
            }
            1 => {
                let s = shell.center.state.clone();
                out.check(s.volume.is_some(), format!("Volume is known: {:?}", s.volume));
                // Desktop computers may have neither.
                out.note(format!("Brightness {:?}, Wi-Fi {:?}, Bluetooth {:?}", s.brightness, s.wifi, s.bluetooth));
                out.note(format!("Media player present: {}", s.track.is_some()));
                picture(shell.center.panel.rect(), "shot-center.bmp")?;
                before = s.clone();
                before_dark = system::is_dark();
                click(shell, center_of(Part::Dark))?;
                // Slider positions 30% and 45%.
                click(shell, slider_point(Part::Volume, 0.3))?;
                if s.brightness.is_some() {
                    click(shell, slider_point(Part::Brightness, 0.45))?;
                }
                2_500
            }
            2 => {
                out.check(marsa_platform::cursor::is_ours(), "Our pointer returns by itself");
                let volume = Speakers::open().map(|s| s.volume()).unwrap_or(-1.0);
                out.check(
                    (volume - 0.3).abs() < 0.02,
                    format!("Volume slider: set to 30%, Windows says {:.0}%", volume * 100.0),
                );
                out.check(system::is_dark() != before_dark, "Dark mode button: Windows switched");
                click(shell, center_of(Part::Dark))?;
                if before.brightness.is_some() {
                    shell.center.state.brightness = None;
                    shell.worker.ask(Job::Brightness);
                }
                2_500
            }
            3 => {
                out.check(system::is_dark() == before_dark, "Dark mode button: Windows switched back");
                if let Some(old) = before.brightness {
                    let now = shell.center.state.brightness.unwrap_or(-1.0);
                    out.check(
                        (now - 0.45).abs() < 0.06,
                        format!("Brightness slider: set to 45%, Windows says {:.0}%", now * 100.0),
                    );
                    shell.worker.ask(Job::SetBrightness(old));
                }
                if let (Some(old), Ok(speakers)) = (before.volume, Speakers::open()) {
                    speakers.set_volume(old);
                }
                click(shell, center_of(Part::WifiList))?;
                7_000
            }
            4 => {
                let networks = shell.center.state.page.as_ref().and_then(|p| p.networks.clone());
                match (before.wifi, networks) {
                    (Some(true), Some(Ok(list))) => {
                        let joined = list.iter().any(|n| n.connected);
                        out.check(
                            !list.is_empty(),
                            format!("Wi-Fi list shows {} networks, connected to one: {joined}", list.len()),
                        );
                    }
                    (Some(true), other) => {
                        let why = match other {
                            Some(Err(p)) => format!("{p:?}"),
                            _ => "no answer".into(),
                        };
                        out.check(false, format!("Wi-Fi list ({why})"));
                    }
                    _ => out.note("Wi-Fi list skipped, Wi-Fi is off or missing".into()),
                }
                picture(shell.center.panel.rect(), "shot-wifi.bmp")?;
                shell.center.handle(&shell.gpu, &shell.worker, ESCAPE)?;
                out.check(shell.center.state.page.is_none(), "Escape leads back from the list");
                match before.bluetooth {
                    // Switching it on opens the list by itself.
                    Some(false) => click(shell, center_of(Part::Bluetooth))?,
                    Some(true) => click(shell, center_of(Part::BluetoothList))?,
                    None => out.note("Bluetooth skipped, there is no adapter".into()),
                }
                9_000
            }
            5 => {
                if before.bluetooth.is_some() {
                    out.check(shell.center.state.bluetooth == Some(true), "Bluetooth button: Windows says it is on");
                    let page = shell.center.state.page.clone();
                    let devices = page.and_then(|p| p.paired);
                    out.check(devices.is_some(), "Bluetooth list opens and answers");
                    for d in devices.iter().flatten() {
                        let kind = if d.audio { "can be connected from here" } else { "connects by itself" };
                        let (reachable, all) = bluetooth::reachable_functions(d);
                        out.note(format!(
                            "Paired device: connected {}, {kind}, {reachable} of {all} audio functions reachable",
                            d.connected
                        ));
                    }
                    picture(shell.center.panel.rect(), "shot-bluetooth.bmp")?;
                    if before.bluetooth == Some(false) {
                        shell.worker.ask(Job::SetBluetooth(false));
                    }
                }
                4_000
            }
            6 => {
                if before.bluetooth == Some(false) {
                    out.check(shell.center.state.bluetooth == Some(false), "Bluetooth is off again, as before");
                }
                shell.center.close(&shell.worker)?;
                let was = system::starts_with_windows();
                shell.execute(Command::Autostart)?;
                let flipped = system::starts_with_windows() != was;
                shell.execute(Command::Autostart)?;
                out.check(
                    flipped && system::starts_with_windows() == was,
                    "Start with Windows can be turned on and off",
                );
                1_000
            }
            7 => {
                // From here on without Control Center, so the island may show the volume.
                if let Ok(speakers) = Speakers::open() {
                    let v = speakers.volume();
                    speakers.set_volume(if v > 0.5 { v - 0.04 } else { v + 0.04 });
                }
                700
            }
            8 => {
                let face = shell.island.as_ref().and_then(|i| i.shown.clone());
                out.check(matches!(face, Some(Face::Volume(_))), "The island shows a volume change");
                if let Some((_, bar)) = shell.topbars.first() {
                    let w = (400.0 * k) as i32;
                    picture(Rect { x: full.x + (full.w - w) / 2, w, ..bar.rect }, "shot-island.bmp")?;
                }
                if let (Some(old), Ok(speakers)) = (before.volume, Speakers::open()) {
                    speakers.set_volume(old);
                }
                out.check(shell.hook.is_some(), "Alt+Tab is taken over");
                front = apps::foreground();
                shell.switch(SwitchKey::Next)?;
                1_200
            }
            9 => {
                let all = shell.switcher.windows();
                let ms = shell.switch_took_ms.unwrap_or(9_999);
                out.check(ms <= 250, format!("Alt+Tab appears {ms} ms after the key (limit 250)"));
                out.check(
                    shell.switcher.panel.is_open() && shell.switcher.thumbs.count() == all.len(),
                    format!("Alt+Tab shows live previews of {} windows", all.len()),
                );
                picture(shell.switcher.panel.rect(), "shot-switcher.bmp")?;
                chosen = if all.first() == Some(&front) { all.get(1).copied() } else { all.first().copied() };
                shell.switch(SwitchKey::Choose)?;
                1_200
            }
            10 => {
                out.check(
                    chosen.is_some_and(|w| apps::foreground() == w),
                    "Letting go of Alt goes to the chosen window",
                );
                if front != 0 {
                    apps::switch_to(front);
                }
                // Rest the mouse on an app with windows.
                if let Some(i) = shell.dock.items.iter().position(|i| !i.windows.is_empty()) {
                    let x = shell.dock.layout.center(i) as i32;
                    shell.dock.point_at(Some(x))?;
                    shell.update_preview()?;
                }
                1_500
            }
            11 => {
                let n = shell.switcher.thumbs.count();
                out.check(
                    shell.switcher.panel.is_open() && n > 0,
                    format!("Resting on a dock icon previews its {n} window(s)"),
                );
                let (r, d) = (shell.switcher.panel.rect(), shell.dock.layout);
                let y = shell.dock.window.origin().1;
                picture(Rect { h: y + d.height - r.y, ..r }, "shot-preview.bmp")?;
                shell.dock.point_at(None)?;
                shell.update_preview()?;
                1_200
            }
            12 => {
                out.check(!shell.switcher.panel.window.is_visible(), "The previews go away again");
                // Move the first icon one place to the right and back.
                let paths = |s: &Shell| {
                    s.dock.items.iter().filter(|i| i.pinned).map(|i| i.app.path.clone()).collect::<Vec<_>>()
                };
                let old = paths(shell);
                if old.len() > 1 {
                    drag(shell, 0, 1)?;
                    let new = paths(shell);
                    out.check(new[0] == old[1] && new[1] == old[0], "Dragging changes the order of the icons");
                    drag(shell, 1, 0)?;
                    out.check(paths(shell) == old, "Dragging back restores it");
                }
                500
            }
            13 => {
                out.check(!shell.center.panel.window.is_visible(), "Control Center closes");
                let start = Instant::now();
                shell.execute(Command::Search)?;
                let ms = start.elapsed().as_millis();
                out.check(shell.finder.panel.is_open() && ms < 250, format!("Search opens in {ms} ms (limit 250)"));
                2_000
            }
            14 => {
                let n = shell.finder.apps.len();
                out.check(n > 10, format!("Search knows {n} apps"));
                type_text(shell, "15% of 80")?;
                out.check(shell.finder.hits.first() == Some(&Hit::Answer("12".into())), "Calculates 15% of 80 = 12");
                type_text(shell, "")?;
                let start = Instant::now();
                type_text(shell, "se")?;
                let ms = start.elapsed().as_millis() / 2;
                out.check(ms < 60, format!("Results follow typing within {ms} ms per letter (limit 60)"));
                out.check(shell.finder.hits.iter().any(|h| matches!(h, Hit::App(_))), "Finds installed apps");
                1_500
            }
            15 => {
                let (w, h) = ((finder::WIDTH * k) as i32, (finder::height(7) * k) as i32);
                picture(Rect { x: full.x + (full.w - w) / 2, y: full.y + full.h / 5, w, h }, "shot-search.bmp")?;
                type_text(shell, "shut down")?;
                shell.finder.handle(&shell.gpu, &shell.worker, Event::Key { code: 0x0D, ctrl: false })?;
                out.check(shell.finder.panel.is_open(), "Shutting down asks for a second Enter");
                shell.finder.close()?;
                4_000
            }
            16 => {
                out.check(!shell.finder.panel.window.is_visible(), "Search closes");
                front = apps::foreground();
                let start = Instant::now();
                shell.execute(Command::Overview)?;
                let ms = start.elapsed().as_millis();
                out.check(shell.mission.is_open() && ms < 350, format!("Overview starts within {ms} ms (limit 350)"));
                1_500
            }
            17 => {
                let places = shell.mission.places();
                let apart =
                    |a: &Rect, b: &Rect| a.x + a.w <= b.x || b.x + b.w <= a.x || a.y + a.h <= b.y || b.y + b.h <= a.y;
                let clear = places.iter().enumerate().all(|(i, a)| places[i + 1..].iter().all(|b| apart(&a.1, &b.1)));
                out.check(
                    !shell.mission.is_moving() && clear,
                    format!("Overview shows {} windows side by side", places.len()),
                );
                let small = marsa_platform::backdrop::screen(full).context("reading the screen")?.shrink(2);
                let path = std::env::current_exe()?.with_file_name("shot-mission.bmp");
                marsa_platform::probe::save_image(&small, &path)?;
                let last = places.len().checked_sub(1);
                chosen = last.map(|i| places[i].0);
                shell.mission.close(last)?;
                1_200
            }
            18 => {
                out.check(
                    !shell.mission.window.is_visible() && chosen.is_none_or(|w| apps::foreground() == w),
                    "Choosing a window there brings it forward",
                );
                if front != 0 {
                    apps::switch_to(front);
                }
                if let Some(w) = shell.edges.window_of(Command::Overview) {
                    shell.edges.handle(w, Event::PointerMoved { x: 0, y: 0 });
                }
                1_200
            }
            19 => {
                out.check(shell.mission.is_open(), "The upper left corner opens Overview");
                shell.edges.handle(shell.edges.window_of(Command::Overview).unwrap_or(0), Event::PointerLeft);
                shell.mission.close(None)?;
                let (w, h) = (work.w / 3, work.h / 3);
                let numbers = [work.x + w, work.y + h, w, h, w / 2];
                app = Some(TestApp(
                    std::process::Command::new(std::env::current_exe()?)
                        .args(["--test-card", "--as-app"])
                        .args(numbers.map(|n| n.to_string()))
                        .spawn()
                        .context("starting the test app")?,
                ));
                2_500
            }
            20 => {
                let pid = app.as_ref().map_or(0, |a| a.0.id());
                let all = shell.dock.items.iter().flat_map(|i| &i.windows);
                card = all.copied().find(|w| marsa_platform::probe::owner_of(*w) == pid);
                out.check(card.is_some(), "The test window is open");
                if let Some(w) = card {
                    card_at = tile::frame(w);
                    shell.snap_window(w, Side::Left);
                }
                900
            }
            21 | 22 => {
                let row = if step - 1 == 21 { Row::Full } else { Row::Top };
                let gap = shell.dock.behaviour().windows.tile_gap as f32 * k;
                let wanted = zones::place(Column::Left(Share::Half), row, work, gap as i32);
                let now = card.map(tile::frame).unwrap_or_default();
                let name = if row == Row::Full { "half" } else { "quarter" };
                out.check(near(now, wanted), format!("Win+arrows: a window glides to a {name} of the screen"));
                if !near(now, wanted) {
                    out.note(format!("Window is at {now:?}, wanted {wanted:?}"));
                }
                if let Some(w) = card {
                    // From the quarter down to half, lower quarter and its old place.
                    let keys: &[Side] = if row == Row::Full { &[Side::Up] } else { &[Side::Down; 3] };
                    keys.iter().for_each(|k| shell.snap_window(w, *k));
                }
                900
            }
            23 => {
                let now = card.map(tile::frame).unwrap_or_default();
                out.check(near(now, card_at), "Win+down brings it back to where it was");
                app = None;
                let item = shell.dock.items.iter().find(|i| i.pinned && !i.windows.is_empty());
                if let Some(path) = item.map(|i| i.app.path.clone()) {
                    shell.dock.menu = Some(Some(path));
                }
                1_200
            }
            24 => {
                let rows = &shell.menu.rows;
                let count = |f: fn(&Action) -> bool| {
                    rows.iter().filter(|r| matches!(r, menu::Row::Item(.., a) if f(a))).count()
                };
                let (windows, files) =
                    (count(|a| matches!(a, Action::Window(_))), count(|a| matches!(a, Action::File(_))));
                out.check(
                    shell.menu.panel.is_open() && windows > 0,
                    format!("A right click lists {windows} window(s) and {files} recent file(s)"),
                );
                for item in &shell.dock.items {
                    let n = marsa_platform::recent::files(&item.app.id, 6).len();
                    out.note(format!("Recent files of {}: {n}", item.app.name));
                }
                picture(shell.menu.panel.rect(), "shot-menu.bmp")?;
                shell.menu.handle(&shell.gpu, ESCAPE)?;
                4_000
            }
            25 => {
                out.check(!shell.menu.panel.window.is_visible(), "Escape closes the menu");
                if shell.dock.pose.icons.len() > 1 {
                    let d = &mut shell.dock;
                    let x = ((d.pose.icons[0].0 + d.pose.icons[1].0) / 2.0) as i32;
                    let y = (d.layout.icon_bottom - d.layout.icon_base / 2.0) as i32;
                    d.ignore_mouse = false;
                    d.handle(Event::ContextMenu { x, y })?;
                    d.ignore_mouse = true;
                    out.check(d.menu.take() == Some(None), "A right click between two icons is for the dock itself");
                }
                let shown = shell.sides.shown();
                out.check(shown == (true, true), format!("Numbers and signature beside the dock: {shown:?}"));
                let r = shell.sides.reading;
                out.check(r.ram > 0 && r.cpu <= 100, format!("Numbers beside the dock: {r:?}"));
                let (a, b) = shell.sides.areas();
                picture(Rect { w: b.x + b.w - a.x, ..a }, "shot-sides.bmp")?;
                match shell.notices_allowed {
                    Some(true) => out.note("Notifications can be counted".into()),
                    other => out.note(format!("Notifications cannot be counted: {other:?}")),
                }
                let badges = shell.dock.items.iter().filter_map(|i| Some((i.app.name.as_str(), i.badge.as_deref()?)));
                out.note(format!("Badges: {:?}", badges.collect::<Vec<_>>()));
                // Files are moved between two folders of our own, never the user's.
                let base = std::env::temp_dir().join(format!("shell-move-{}", std::process::id()));
                let (from, to) = (base.join("from"), base.join("to"));
                std::fs::create_dir_all(&from)?;
                std::fs::create_dir_all(&to)?;
                std::fs::write(from.join("test.txt"), "test")?;
                files::move_to(vec![from.join("test.txt").to_string_lossy().into_owned()], to);
                moved = base;
                let place = |p| shell.dock.items.iter().find(|i| i.place == Some(p)).map(|i| i.app.path.clone());
                out.check(place(Place::Bin).is_some(), "The Recycle Bin is in the dock");
                let downloads = place(Place::Downloads);
                out.check(downloads.is_some(), "Downloads is in the dock");
                shell.dock.menu = downloads.map(Some);
                1_500
            }
            26 => {
                out.check(
                    moved.join("to/test.txt").is_file() && !moved.join("from/test.txt").exists(),
                    "A dropped file is moved",
                );
                let _ = std::fs::remove_dir_all(&moved);
                let n = shell.menu.rows.iter().filter(|r| matches!(r, menu::Row::Item(.., Action::File(_)))).count();
                out.check(shell.menu.panel.is_open() && n > 0, "A click on Downloads lists the newest files");
                shell.menu.handle(&shell.gpu, ESCAPE)?;
                // What a click on the signature does.
                shell.execute(Command::Signature)?;
                out.check(shell.rename.panel.is_open(), "A click on the signature lets you change it");
                shell.rename.text.clear();
                for e in "Test Name".chars().map(Event::Text) {
                    shell.rename.handle(&shell.gpu, e)?;
                }
                picture(shell.rename.panel.rect(), "shot-rename.bmp")?;
                if let Some(name) = shell.rename.handle(&shell.gpu, Event::Key { code: 0x0D, ctrl: false })? {
                    shell.dock.set_value("sides", "signature", &marsa_config::quoted(&name));
                }
                4_000
            }
            27 => {
                shell.open_settings(Page::Dock)?;
                press(shell, Key::Downloads, 0)?;
                1_200
            }
            28 => {
                picture(shell.settings.panel.rect(), "shot-settings.bmp")?;
                let gone = !shell.dock.items.iter().any(|i| i.place == Some(Place::Downloads));
                out.check(gone, "Settings: switching Downloads off takes it out of the dock");
                press(shell, Key::Downloads, 0)?;
                shell.open_settings(Page::Look)?;
                // The sixth colour is blue.
                press(shell, Key::Accent, 5)?;
                press(shell, Key::IconSize, 0)?;
                1_500
            }
            29 => {
                picture(shell.settings.panel.rect(), "shot-settings-look.bmp")?;
                let back = shell.dock.items.iter().any(|i| i.place == Some(Place::Downloads));
                out.check(back, "Settings: and switching it on brings it back");
                let color = shell.dock.behaviour().cursor.color;
                out.check(color == Rgb(0x2F, 0x7B, 0xFF), format!("Settings: a click changes the colour ({color:?})"));
                // The middle of the slider.
                let size = shell.dock.style().icon_size;
                out.check(size == 50.0, format!("Settings: the slider changes the icon size to {size}"));
                press(shell, Key::Theme, 3)?;
                1_500
            }
            30 => {
                let size = shell.dock.style().icon_size;
                out.check(
                    shell.facts().preset == "minimal" && size == 40.0,
                    "Settings: another theme replaces the look",
                );
                press(shell, Key::Theme, 1)?;
                shell.settings.panel.close()?;
                4_000
            }
            31 => {
                let (w, h) = (work.w / 4, work.h / 4);
                for i in 0..3 {
                    let numbers = [work.x + w + i * 60, work.y + h + i * 60, w, h, w / 2];
                    crowd.push(TestApp(
                        std::process::Command::new(std::env::current_exe()?)
                            .args(["--test-card", "--as-app"])
                            .args(numbers.map(|n| n.to_string()))
                            .spawn()
                            .context("starting the test windows")?,
                    ));
                }
                3_000
            }
            32 => {
                let mine: Vec<u32> = crowd.iter().map(|a| a.0.id()).collect();
                let ours = |w: &isize| mine.contains(&marsa_platform::probe::owner_of(*w));
                let i = shell.dock.items.iter().position(|i| i.windows.iter().any(ours));
                out.check(i.is_some(), "Three windows of one app are open");
                if let Some(i) = i {
                    let x = shell.dock.layout.center(i) as i32;
                    shell.dock.point_at(Some(x))?;
                    shell.update_preview()?;
                }
                1_500
            }
            33 | 34 => {
                // The same place twice: the next window has to move there.
                let before = shell.switcher.windows();
                if step - 1 == 33 {
                    close_at = shell.switcher.close_point(0).unwrap_or_default();
                }
                let (x, y) = close_at;
                shell.switcher.handle(&shell.gpu, Event::PointerMoved { x, y })?;
                shell.switcher.handle(&shell.gpu, Event::Click { x, y })?;
                let left = shell.switcher.windows();
                out.check(
                    before.len() > 1 && shell.switcher.panel.is_open() && left.len() + 1 == before.len(),
                    format!("Closing a window in the previews keeps the other {} open", left.len()),
                );
                picture(shell.switcher.panel.rect(), "shot-preview-closed.bmp")?;
                1_500
            }
            35 => {
                let gone = crowd.iter_mut().filter_map(|a| a.0.try_wait().ok().flatten()).count();
                out.check(gone == 2, format!("Both windows were really closed ({gone})"));
                crowd.clear();
                shell.dock.point_at(None)?;
                shell.update_preview()?;
                4_000
            }
            36 => {
                let name = shell.dock.behaviour().sides.signature;
                out.check(name == "Test Name", format!("The new signature is saved: {name}"));
                // What the regular work costs, to find what keeps an idle shell busy.
                let mut cost = |name: &str, work: &mut dyn FnMut()| {
                    let (start, before) = (Instant::now(), Usage::read().cpu_seconds);
                    (0..20).for_each(|_| work());
                    let cpu = (Usage::read().cpu_seconds - before) * 50.0;
                    out.note(format!("{name}: {:.2} ms, CPU {cpu:.2} ms", start.elapsed().as_secs_f64() * 50.0));
                };
                let mut meter = marsa_platform::stats::Meter::default();
                cost("Reading the numbers", &mut || _ = meter.read());
                cost("Looking at the Recycle Bin", &mut || drop(files::bin_stamp()));
                cost("Looking at the notification store", &mut || _ = marsa_platform::notices::stamp());
                cost("Updating badges", &mut || drop(shell.dock.update_badges()));
                cost("Drawing the numbers", &mut || drop(shell.sides.redraw(&shell.gpu)));

                idle = Some((Instant::now(), Usage::read()));
                15_000
            }
            _ => {
                if let Some((since, before)) = idle {
                    let now = Usage::read();
                    let cpu = 100.0 * (now.cpu_seconds - before.cpu_seconds) / since.elapsed().as_secs_f64();
                    let ram = mb(now.private_working_set);
                    out.check(cpu < 0.5, format!("Idle CPU {cpu:.2}% of one core (limit 0.5%)"));
                    out.check(
                        ram > 0.0 && ram < RAM_LIMIT_MB,
                        format!("RAM with everything running {ram:.1} MB (limit {RAM_LIMIT_MB} MB)"),
                    );
                    out.note(format!("Committed private memory: {:.1} MB", mb(now.private_commit)));
                }
                out.note(format!("Scaling: {:.0}%, {:?}", k * 100.0, shell.dock.effects));
                out.save("Shell self-test", "shell-report.txt")?;
                return Ok(None);
            }
        };
        Ok(Some(wait))
    })
}
