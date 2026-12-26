use crate::ConfigError;
use marsa_core::spring::SpringParams;
use marsa_core::style::{Rgb, Style};
use serde::Deserialize;
use std::ops::RangeInclusive;
use toml::Spanned;

/// Name, title and contents of each built-in theme.
pub const PRESETS: &[(&str, &str, &str)] = &[
    ("glass-dark", "Glass Dark", include_str!("../../../assets/themes/glass-dark.toml")),
    ("clear-glass", "Clear Glass", include_str!("../../../assets/themes/clear-glass.toml")),
    ("frosted-light", "Frosted Light", include_str!("../../../assets/themes/frosted-light.toml")),
    ("minimal", "Minimal", include_str!("../../../assets/themes/minimal.toml")),
];
const DEFAULT_PRESET: &str = PRESETS[0].0;
const FILE: &str = "theme.toml";

type Num = Option<Spanned<f32>>;
type Text = Option<Spanned<String>>;

#[derive(Default, Deserialize)]
#[serde(default, deny_unknown_fields)]
struct ThemeFile {
    extends: Text,
    material: Material,
    border: Border,
    dock: Dock,
    motion: Motion,
}

#[derive(Clone, Copy, Deserialize)]
#[serde(rename_all = "lowercase")]
enum Kind {
    Lens,
    Frost,
}

#[derive(Clone, Copy, Deserialize)]
#[serde(rename_all = "lowercase")]
enum IconStyle {
    Tile,
    Original,
}

#[derive(Default, Deserialize)]
#[serde(default, deny_unknown_fields)]
struct Material {
    glass: Option<Kind>,
    tint: Text,
    tint_opacity: Num,
    blur: Num,
    saturation: Num,
    shine: Num,
    corner_radius: Num,
}

#[derive(Default, Deserialize)]
#[serde(default, deny_unknown_fields)]
struct Border {
    color: Text,
    opacity: Num,
    thickness: Num,
}

#[derive(Default, Deserialize)]
#[serde(default, deny_unknown_fields)]
struct Dock {
    icon_style: Option<IconStyle>,
    icon_size: Num,
    spacing: Num,
    padding: Num,
    margin_bottom: Num,
    magnification: Num,
    influence_radius: Num,
}

#[derive(Default, Deserialize)]
#[serde(default, deny_unknown_fields)]
struct Motion {
    spring: Spring,
}

#[derive(Default, Deserialize)]
#[serde(default, deny_unknown_fields)]
struct Spring {
    stiffness: Num,
    damping: Num,
    mass: Num,
}

/// What the presets are layered onto; `glass-dark` sets every value.
const BLANK: Style = Style {
    lens: false,
    tint: Rgb(0, 0, 0),
    tint_opacity: 1.0,
    blur: 0.0,
    saturation: 1.0,
    shine: 0.0,
    corner_radius: 0.0,
    border_color: Rgb(0, 0, 0),
    border_opacity: 0.0,
    border_thickness: 0.0,
    icon_size: 48.0,
    spacing: 0.0,
    padding: 0.0,
    margin_bottom: 0.0,
    magnification: 1.0,
    influence_radius: 100.0,
    tiles: false,
    spring: SpringParams { stiffness: 320.0, damping: 26.0, mass: 1.0 },
};

pub fn preset(name: &str) -> Option<Style> {
    let (.., text) = PRESETS.iter().find(|p| p.0 == name)?;
    // Built-in files are covered by tests, so this cannot fail at run time.
    layer(text, name != DEFAULT_PRESET).ok()
}

pub fn parse_theme(text: &str) -> Result<Style, ConfigError> {
    layer(text, true)
}

fn layer(text: &str, has_base: bool) -> Result<Style, ConfigError> {
    let file: ThemeFile = toml::from_str(text).map_err(|e| ConfigError::toml(FILE, text, e))?;
    let base = match &file.extends {
        Some(name) => preset(name.get_ref()).ok_or_else(|| {
            let known: Vec<_> = PRESETS.iter().map(|p| p.0).collect();
            let message = format!("unknown theme \"{}\", choose one of: {}", name.get_ref(), known.join(", "));
            ConfigError::at(FILE, text, Some(name.span()), message)
        })?,
        None if has_base => preset(DEFAULT_PRESET).unwrap_or(BLANK),
        None => BLANK,
    };

    let num = |value: &Num, name: &str, range: RangeInclusive<f32>, base: f32| match value {
        None => Ok(base),
        Some(v) if range.contains(v.get_ref()) => Ok(*v.get_ref()),
        Some(v) => Err(ConfigError::at(
            FILE,
            text,
            Some(v.span()),
            format!("{name} is {}, it must be between {} and {}", v.get_ref(), range.start(), range.end()),
        )),
    };
    let color = |value: &Text, name: &str, base: Rgb| match value {
        None => Ok(base),
        Some(v) => parse_color(v.get_ref()).ok_or_else(|| {
            let message = format!("{name} is \"{}\", it must look like \"#1C1C1E\"", v.get_ref());
            ConfigError::at(FILE, text, Some(v.span()), message)
        }),
    };

    let ThemeFile { material: m, border: b, dock: d, motion: Motion { spring: s }, .. } = &file;
    let spring = SpringParams {
        stiffness: num(&s.stiffness, "stiffness", 50.0..=2000.0, base.spring.stiffness)?,
        damping: num(&s.damping, "damping", 4.0..=200.0, base.spring.damping)?,
        mass: num(&s.mass, "mass", 0.2..=5.0, base.spring.mass)?,
    };
    // Each value can be fine alone while the combination wobbles for many seconds, which
    // would also keep the dock rendering, or is too stiff to simulate.
    let span = [&s.damping, &s.mass, &s.stiffness].into_iter().flatten().next().map(|v| v.span());
    let decay = spring.damping / spring.mass;
    if spring.damping_ratio() < 0.12 || decay < 4.0 {
        return Err(ConfigError::at(FILE, text, span, "this spring would keep wobbling: raise damping or lower mass"));
    }
    if decay > 400.0 {
        return Err(ConfigError::at(FILE, text, span, "this spring is overdamped: lower damping or raise mass"));
    }

    Ok(Style {
        lens: m.glass.map_or(base.lens, |k| matches!(k, Kind::Lens)),
        tint: color(&m.tint, "tint", base.tint)?,
        tint_opacity: num(&m.tint_opacity, "tint_opacity", 0.0..=1.0, base.tint_opacity)?,
        blur: num(&m.blur, "blur", 0.0..=60.0, base.blur)?,
        saturation: num(&m.saturation, "saturation", 0.0..=3.0, base.saturation)?,
        shine: num(&m.shine, "shine", 0.0..=1.0, base.shine)?,
        corner_radius: num(&m.corner_radius, "corner_radius", 0.0..=60.0, base.corner_radius)?,
        border_color: color(&b.color, "color", base.border_color)?,
        border_opacity: num(&b.opacity, "opacity", 0.0..=1.0, base.border_opacity)?,
        border_thickness: num(&b.thickness, "thickness", 0.0..=4.0, base.border_thickness)?,
        icon_size: num(&d.icon_size, "icon_size", 24.0..=128.0, base.icon_size)?,
        spacing: num(&d.spacing, "spacing", 0.0..=40.0, base.spacing)?,
        padding: num(&d.padding, "padding", 0.0..=32.0, base.padding)?,
        margin_bottom: num(&d.margin_bottom, "margin_bottom", 0.0..=100.0, base.margin_bottom)?,
        magnification: num(&d.magnification, "magnification", 1.0..=2.5, base.magnification)?,
        influence_radius: num(&d.influence_radius, "influence_radius", 40.0..=400.0, base.influence_radius)?,
        tiles: d.icon_style.map_or(base.tiles, |k| matches!(k, IconStyle::Tile)),
        spring,
    })
}

pub(crate) fn parse_color(s: &str) -> Option<Rgb> {
    let hex = s.strip_prefix('#').filter(|h| h.len() == 6 && h.bytes().all(|b| b.is_ascii_hexdigit()))?;
    let n = u32::from_str_radix(hex, 16).ok()?;
    Some(Rgb((n >> 16) as u8, (n >> 8) as u8, n as u8))
}

/// Is this the top-level `extends` line? (`line` comes from before the first `[heading]`.)
fn is_extends(line: &str) -> bool {
    line.trim_start().strip_prefix("extends").is_some_and(|rest| rest.trim_start().starts_with('='))
}

fn head(text: &str) -> impl Iterator<Item = &str> {
    text.split_inclusive('\n').take_while(|l| !l.trim_start().starts_with('['))
}

/// Points `theme.toml` at another preset, leaving comments and every other line alone.
pub fn with_preset(text: &str, name: &str) -> String {
    let line = format!("extends = \"{name}\"");
    let mut at = 0;
    for old in head(text) {
        if is_extends(old) {
            let body = old.trim_end_matches(['\r', '\n']);
            return format!("{}{line}{}", &text[..at], &text[at + body.len()..]);
        }
        at += old.len();
    }
    let newline = if text.contains("\r\n") { "\r\n" } else { "\n" };
    format!("{line}{newline}{text}")
}

pub fn current_preset(text: &str) -> String {
    let named = toml::from_str::<ThemeFile>(text).ok().and_then(|t| t.extends).map(|n| n.into_inner());
    named.unwrap_or_else(|| DEFAULT_PRESET.into())
}

pub fn next_preset(text: &str) -> &'static str {
    let current = current_preset(text);
    let i = PRESETS.iter().position(|p| p.0 == current).map_or(0, |i| i + 1);
    PRESETS[i % PRESETS.len()].0
}

#[cfg(test)]
mod tests {
    use super::*;

    const SHIPPED: &str = include_str!("../../../assets/defaults/theme.toml");

    #[test]
    fn every_preset_loads_and_base_sets_everything() {
        for p in PRESETS {
            if let Err(e) = layer(p.2, p.0 != DEFAULT_PRESET) {
                panic!("{}: {e}", p.0);
            }
        }
        let base = PRESETS[0].2;
        for key in ["blur", "saturation", "shine", "thickness", "spacing", "padding", "margin_bottom", "mass"] {
            assert!(base.contains(key), "glass-dark must set {key}");
        }
    }

    #[test]
    fn shipped_file_and_its_commented_examples_match_its_preset() {
        let clear = preset("clear-glass").unwrap();
        let dark = preset("glass-dark").unwrap();
        assert_eq!((dark.tint, dark.tint_opacity, dark.icon_size), (Rgb(0x1C, 0x1C, 0x1E), 0.55, 48.0));
        assert_eq!(parse_theme(SHIPPED), Ok(clear));
        assert_eq!(parse_theme(""), Ok(dark));
        let uncommented: String = SHIPPED
            .lines()
            .map(|l| if l.contains(" = ") { l.trim_start_matches("# ") } else { l })
            .fold(String::new(), |s, l| s + l + "\n");
        assert_eq!(parse_theme(&uncommented), Ok(clear));
    }

    #[test]
    fn overrides_apply_on_top_of_preset() {
        let s = parse_theme("extends = \"minimal\"\n[material]\ntint = \"#ff8000\"\nblur = 12").unwrap();
        assert_eq!((s.tint, s.blur, s.icon_size), (Rgb(255, 128, 0), 12.0, 40.0));
    }

    #[test]
    fn errors_name_file_line_and_problem() {
        let cases = [
            ("[dock]\n\nicon_size = 900", 3, "between 24 and 128"),
            ("[dock]\r\nicon_size = \"big\"", 2, ""),
            ("[material]\ntint = \"red\"", 2, "#1C1C1E"),
            ("[material]\ntint = \"#12345é\"", 2, "#1C1C1E"),
            ("# x\nextends = \"nope\"", 2, "glass-dark"),
            ("[dock]\nicon_sise = 40", 2, "icon_sise"),
            ("[dock\nicon_size = 40", 1, ""),
            ("[motion.spring]\nstiffness = 2000\ndamping = 4", 3, "wobbling"),
            ("[motion.spring]\nmass = 0.2\ndamping = 200", 3, "overdamped"),
            ("[dock]\nicon_size = nan", 2, "between"),
        ];
        for (text, line, part) in cases {
            let e = parse_theme(text).expect_err(text);
            assert_eq!(e.line, Some(line), "{text}: {e}");
            assert!(e.message.contains(part), "{text}: {e}");
        }
    }

    #[test]
    fn switching_preset_keeps_the_rest_of_the_file() {
        let switched = with_preset(SHIPPED, "minimal");
        assert_eq!(parse_theme(&switched), Ok(preset("minimal").unwrap()));
        assert_eq!(with_preset(&switched, "clear-glass"), SHIPPED);
        assert_eq!(with_preset("a\r\n extends=\"x\" # hi\r\n[b]", "y"), "a\r\nextends = \"y\"\r\n[b]");
        assert_eq!(with_preset("[dock]\nextends = 1", "minimal"), "extends = \"minimal\"\n[dock]\nextends = 1");
    }

    #[test]
    fn next_preset_cycles_through_all() {
        let mut text = String::new();
        let mut seen = vec![];
        for _ in PRESETS {
            text = with_preset(&text, next_preset(&text));
            seen.push(text.clone());
        }
        seen.dedup();
        assert_eq!(seen.len(), PRESETS.len());
        assert_eq!(next_preset("not [ valid"), next_preset(""));
    }
}
