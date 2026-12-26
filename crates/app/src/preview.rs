//! Draws the panels into picture files, to judge a design without running the shell.
use crate::island::{self, Face};
use crate::pages::{Kind, Page, Target};
use crate::popover::Accent;
use crate::{center, finder, menu, mission, rename, settings, sides, switcher, topbar};
use anyhow::Result;
use marsa_core::cards;
use marsa_core::glass::{self, Glass, Image, Shape};
use marsa_core::layout::Rect;
use marsa_core::style::Rgb;
use marsa_platform::bluetooth::Device;
use marsa_platform::stats::Reading;
use marsa_platform::wifi::Network;
use marsa_platform::worker::Track;
use marsa_ui::canvas::{Area, Canvas, glyph};
use marsa_ui::draw_offscreen;

const SCALE: f32 = 2.0;

/// Bright diagonal waves, the hardest background for readable text.
fn wallpaper(w: i32, h: i32) -> Image {
    let mut image = Image::new(w, h);
    for (i, p) in image.px.iter_mut().enumerate() {
        let (x, y) = ((i as i32 % w) as f32, (i as i32 / w) as f32);
        let wave = ((x - 0.4 * y + 50.0 * (y / 150.0).sin()) / 95.0).sin().max(0.0).powf(0.7);
        let white = ((x - 0.4 * y) / 250.0).sin().max(0.0) * wave;
        let mix = |dark: f32, light: f32| (dark + (light - dark) * wave + (255.0 - light) * white) as u8;
        *p = [mix(60.0, 250.0), mix(20.0, 160.0), mix(6.0, 10.0), 255];
    }
    image
}

fn save(
    name: &str,
    size: (f32, f32),
    areas: &[(Area, f32)],
    tint: f32,
    soft: f32,
    paint: impl FnOnce(&Canvas),
) -> Result<()> {
    let margin = 16.0;
    let px = |v: f32| (v * SCALE).round() as i32;
    let (w, h) = (px(size.0 + 2.0 * margin), px(size.1 + 2.0 * margin));
    let mut picture = wallpaper(w, h);
    let mut behind = picture.clone();
    behind.blur(soft * SCALE);
    let shapes: Vec<Shape> = areas
        .iter()
        .map(|(a, r)| Shape {
            rect: Rect { x: px(a.x + margin), y: px(a.y + margin), w: px(a.w), h: px(a.h) },
            radius: r * SCALE,
        })
        .collect();
    let glass = Glass {
        tint: Rgb(10, 20, 32),
        tint_opacity: tint,
        saturation: 1.35,
        bezel: 18.0 * SCALE,
        refraction: 1.0,
        shine: 0.73,
        rim: 1.4 * SCALE,
    };
    let over = |picture: &mut Image, top: &Image, dx: i32, dy: i32| {
        for (i, p) in top.px.iter().enumerate() {
            let (x, y) = (i as i32 % top.w + dx, i as i32 / top.w + dy);
            let q = &mut picture.px[(y * w + x) as usize];
            (0..3).for_each(|c| q[c] = (p[c] as u32 + q[c] as u32 * (255 - p[3] as u32) / 255).min(255) as u8);
        }
    };
    over(&mut picture, &glass::render(&behind, (0, 0), w, h, &shapes, &glass), 0, 0);
    let contents = draw_offscreen(px(size.0), px(size.1), SCALE, paint)?;
    over(&mut picture, &contents, px(margin), px(margin));
    marsa_platform::probe::save_image(&picture, &std::env::current_exe()?.with_file_name(name))?;
    Ok(())
}

pub fn run() -> Result<()> {
    let state = center::State {
        wifi: Some(true),
        bluetooth: Some(false),
        network: Some("Home network".into()),
        track: Some(Track { title: "A rather long song title".into(), artist: "Some artist".into(), playing: true }),
        brightness: Some(0.7),
        volume: Some(0.35),
        dark: true,
        pressed: None,
        page: None,
    };
    let size = (center::WIDTH, center::HEIGHT);
    save("preview-center.bmp", size, &center::tiles(), 0.22, 3.0, |c| center::paint(c, &state))?;

    let device = |name: &str, connected, audio, paired| Device::example(name, connected, audio, paired);
    let mut page = Page::new(Kind::Bluetooth, Some(true));
    page.paired = Some(vec![device("My headphones", true, true, true), device("Wireless mouse", false, false, true)]);
    page.nearby = vec![device("Living room speaker", false, true, false)];
    page.hovered = Some(Target::Row(1));
    let one = [(Area::new(0.0, 0.0, size.0, size.1), 28.0)];
    save("preview-bluetooth.bmp", size, &one, 0.45, 3.0, |c| page.paint(c))?;
    let mut page = Page::new(Kind::Wifi, Some(true));
    page.password = Some((Network::example("Cafe Wi-Fi"), "secret123".into()));
    save("preview-password.bmp", size, &one, 0.45, 3.0, |c| page.paint(c))?;

    let (cards, size) = cards::layout(&[1.78, 1.33, 0.7, 1.78, 1.6], 900.0);
    let entries: Vec<_> = ["Inbox", "Report.docx", "Phone", "A window with a very long title", "Terminal"]
        .map(|t| switcher::Entry { window: 0, title: t.into(), path: String::new(), icon: None })
        .into();
    let area = [(Area::new(0.0, 0.0, size.0, size.1), 24.0)];
    save("preview-switcher.bmp", size, &area, 0.42, 9.0, |c| switcher::paint(c, &cards, &entries, 1, true))?;
    let song = Track { title: "Some song".into(), artist: "Some artist".into(), playing: true };
    for (name, face) in [
        ("preview-island-volume.bmp", Face::Volume(0.6)),
        ("preview-island-song.bmp", Face::Song(song.clone())),
        ("preview-island-player.bmp", Face::Player(song)),
    ] {
        save(name, face.size(), &[], 0.0, 0.0, |c| island::paint(c, &face))?;
    }

    let accent = Accent::new(Rgb(255, 26, 54));
    let window = |i, title: &str, front, small| (i, title.to_string(), front, small);
    let rows = menu::for_app(menu::AppFacts {
        name: "Notepad".into(),
        pinned: true,
        windows: vec![window(1, "Shopping list.txt - Notepad", true, false), window(2, "Untitled", false, true)],
        files: vec![
            ("Shopping list".into(), "a".into()),
            ("Notes for a very long meeting on Monday".into(), "b".into()),
        ],
        program: Some("notepad.exe".into()),
    });
    let size = (menu::WIDTH, menu::height(&rows));
    let area = [(Area::new(0.0, 0.0, size.0, size.1), 13.0)];
    save("preview-menu.bmp", size, &area, 0.5, 9.0, |c| menu::paint(c, &rows, Some(2), accent))?;

    let screen = Rect { x: 0, y: 0, w: 1000, h: 600 };
    let windows = [(0, 0, 900, 560), (300, 100, 500, 400), (600, 50, 380, 500), (100, 300, 700, 300)]
        .map(|(x, y, w, h)| Rect { x, y, w, h });
    let places = marsa_core::expose::spread(&windows, screen, 34, 38);
    let titles = ["Browser", "Notes", "Phone", "A window with a very long title"];
    save("preview-mission.bmp", (1000.0, 600.0), &[], 0.0, 0.0, |c| {
        let area = |r: &Rect| Area::new(r.x as f32, r.y as f32, r.w as f32, r.h as f32);
        let shown: Vec<_> = places.iter().zip(titles).map(|(r, t)| (area(r), t, None)).collect();
        shown.iter().for_each(|w| c.fill(w.0, 0.0, [0.2, 0.22, 0.26, 1.0]));
        mission::paint(c, &shown, Some(1), accent);
    })?;
    for link in [false, true] {
        let (image, _) = marsa_core::cursor::draw(160, link, Rgb(255, 26, 54));
        let area = Area::new(0.0, 0.0, 80.0, 80.0);
        let name = if link { "preview-pointer-link.bmp" } else { "preview-pointer.bmp" };
        save(name, (80.0, 80.0), &[], 0.0, 0.0, |c| c.picture(area, 160, 160, image.px.as_flattened()))?;
    }

    let facts = settings::Facts {
        behaviour: Default::default(),
        style: marsa_config::preset("clear-glass").expect("built in"),
        preset: "clear-glass".into(),
        signature: "Hazem".into(),
        autostart: true,
    };
    let area = [(Area::new(0.0, 0.0, settings::SIZE.0, settings::SIZE.1), 20.0)];
    for (name, page) in [
        ("preview-settings-look.bmp", settings::Page::Look),
        ("preview-settings-dock.bmp", settings::Page::Dock),
        ("preview-settings-windows.bmp", settings::Page::Windows),
        ("preview-settings-shortcuts.bmp", settings::Page::Shortcuts),
    ] {
        let rows = settings::rows(page, &facts);
        save(name, settings::SIZE, &area, 0.72, 12.0, |c| settings::paint(c, page, &rows, Some(1), accent))?;
    }

    let area = [(Area::new(0.0, 0.0, rename::SIZE.0, rename::SIZE.1), 18.0)];
    save("preview-rename.bmp", rename::SIZE, &area, 0.5, 9.0, |c| rename::paint(c, "Hazem", accent))?;
    let reading = Reading { cpu: 23, ram: 64, down: 3_400_000, up: 42_000 };
    let colors = sides::Colors { accent: Rgb(255, 26, 54), dark_text: false };
    let (stats, name) = ((sides::STATS_WIDTH, 58.0), (sides::SIGNATURE_WIDTH, 58.0));
    save("preview-stats.bmp", stats, &[], 0.0, 0.0, |c| sides::paint_stats(c, 58.0, &reading, colors))?;
    save("preview-signature.bmp", name, &[], 0.0, 0.0, |c| sides::paint_signature(c, 58.0, "Hazem", "3h 12m", colors))?;

    let line = |title: &str, detail: &str, g| finder::Line {
        title: title.into(),
        detail: detail.into(),
        picture: finder::Picture::Glyph(g),
    };
    let lines = [
        line("42", "Enter to copy", glyph::CALCULATOR),
        line("Visual Studio Code", "App", glyph::APP),
        line("Sleep", "Press Enter again", glyph::COMMAND),
        line("Search the web for \"6*7\"", "Browser", glyph::GLOBE),
    ];
    let size = (finder::WIDTH, finder::height(lines.len()));
    let area = [(Area::new(0.0, 0.0, size.0, size.1), 26.0)];
    save("preview-search.bmp", size, &area, 0.5, 9.0, |c| finder::paint(c, "6*7", &lines, 1))?;

    let bar = topbar::State {
        app: "Visual Studio Code".into(),
        time: "15:46".into(),
        date: "Sat 26 Dec".into(),
        battery: Some((64, false)),
        online: true,
        ..Default::default()
    };
    save("preview-topbar.bmp", (900.0, topbar::HEIGHT), &[], 0.0, 0.0, |c| drop(topbar::paint(c, 900.0, &bar)))
}
