use crate::ConfigError;
use marsa_core::command::Command;
use marsa_core::style::Rgb;
use serde::Deserialize;

#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, Deserialize)]
#[serde(rename_all = "lowercase")]
pub enum Motion {
    #[default]
    System,
    Full,
    Reduced,
}

#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, Deserialize)]
#[serde(rename_all = "lowercase")]
pub enum Transparency {
    #[default]
    System,
    On,
    Off,
}

#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, Deserialize)]
#[serde(default, deny_unknown_fields)]
pub struct Effects {
    pub motion: Motion,
    pub transparency: Transparency,
}

/// What happens to the Windows taskbar while the dock runs. It is restored on exit.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, Deserialize)]
#[serde(rename_all = "kebab-case")]
pub enum TaskbarMode {
    AutoHide,
    #[default]
    Hidden,
    Keep,
}

#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, Deserialize)]
#[serde(default, deny_unknown_fields)]
pub struct Taskbar {
    pub mode: TaskbarMode,
}

#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, Deserialize)]
#[serde(rename_all = "lowercase")]
pub enum Hide {
    Smart,
    #[default]
    Never,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq, Deserialize)]
#[serde(default, deny_unknown_fields)]
pub struct Dock {
    pub hide: Hide,
    pub downloads: bool,
    pub recycle_bin: bool,
    /// Numbers of new messages on the icons.
    pub badges: bool,
}

impl Default for Dock {
    fn default() -> Self {
        Self { hide: Hide::default(), downloads: true, recycle_bin: true, badges: true }
    }
}

/// The space left and right of the dock.
#[derive(Clone, Debug, PartialEq, Eq, Deserialize)]
#[serde(default, deny_unknown_fields)]
pub struct Sides {
    pub stats: bool,
    pub signature: String,
}

impl Default for Sides {
    fn default() -> Self {
        Self { stats: true, signature: "auto".into() }
    }
}

#[derive(Clone, Debug, Default, PartialEq, Eq, Deserialize)]
#[serde(default, deny_unknown_fields)]
pub struct Behaviour {
    pub effects: Effects,
    pub dock: Dock,
    pub sides: Sides,
    pub taskbar: Taskbar,
    pub topbar: TopBar,
    pub search: Search,
    pub windows: Windows,
    pub island: Island,
    pub corners: Corners,
    pub cursor: Cursor,
}

/// What happens when the mouse is pushed into a corner of the screen.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum Corner {
    #[default]
    None,
    // The name until version 0.9.
    #[serde(alias = "mission_control")]
    Overview,
    ControlCenter,
    Search,
    ShowDesktop,
    Screenshot,
    Lock,
}

impl Corner {
    pub fn command(self) -> Option<Command> {
        Some(match self {
            Self::None => return None,
            Self::Overview => Command::Overview,
            Self::ControlCenter => Command::ControlCenter,
            Self::Search => Command::Search,
            Self::ShowDesktop => Command::ShowDesktop,
            Self::Screenshot => Command::Screenshot,
            Self::Lock => Command::Lock,
        })
    }
}

#[derive(Clone, Copy, Debug, PartialEq, Eq, Deserialize)]
#[serde(default, deny_unknown_fields)]
pub struct Corners {
    pub top_left: Corner,
    pub top_right: Corner,
    pub bottom_left: Corner,
    pub bottom_right: Corner,
}

impl Default for Corners {
    fn default() -> Self {
        Self {
            top_left: Corner::Overview,
            top_right: Corner::None,
            bottom_left: Corner::None,
            bottom_right: Corner::ShowDesktop,
        }
    }
}

#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, Deserialize)]
#[serde(rename_all = "lowercase")]
pub enum CursorStyle {
    #[default]
    Cyber,
    Windows,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq, Deserialize)]
#[serde(default, deny_unknown_fields)]
pub struct Cursor {
    pub style: CursorStyle,
    #[serde(deserialize_with = "color")]
    pub color: Rgb,
}

impl Default for Cursor {
    fn default() -> Self {
        Self { style: CursorStyle::default(), color: Rgb(0xFF, 0x1A, 0x36) }
    }
}

fn color<'de, D: serde::Deserializer<'de>>(d: D) -> Result<Rgb, D::Error> {
    let text = String::deserialize(d)?;
    let problem = || serde::de::Error::custom(format!("\"{text}\" must look like \"#FF1A36\""));
    crate::theme::parse_color(&text).ok_or_else(problem)
}

/// Takes one value out, so that the default counts again.
pub fn without_value(text: &str, section: &str, key: &str) -> String {
    let heading = format!("[{section}]");
    let mut inside = false;
    text.split_inclusive('\n')
        .filter(|line| {
            let line = line.trim();
            if line.starts_with('[') {
                inside = line.starts_with(&heading);
            }
            !(inside && line.contains('=') && line.split('=').next().unwrap_or_default().trim() == key)
        })
        .collect()
}

/// Writes any text the way `with_value` needs it.
pub fn quoted(text: &str) -> String {
    let text: String = text.chars().filter(|c| !c.is_control()).collect();
    format!("\"{}\"", text.replace('\\', r"\\").replace('"', "\\\""))
}

/// Changes one value in a config file and leaves everything else alone, comments included.
pub fn with_value(text: &str, section: &str, key: &str, value: &str) -> String {
    let newline = if text.contains("\r\n") { "\r\n" } else { "\n" };
    let heading = format!("[{section}]");
    let (mut at, mut inside, mut end) = (0, false, None);
    for line in text.split_inclusive('\n') {
        let trimmed = line.trim();
        if trimmed.starts_with('[') {
            inside = trimmed.starts_with(&heading);
        }
        let name = trimmed.split('=').next().unwrap_or_default().trim();
        if inside && name == key && trimmed.contains('=') {
            let old = line.trim_end_matches(['\r', '\n']);
            let comment = old.find(" #").map_or("", |i| old[i..].trim_start());
            let new = format!("{key} = {value}");
            let gap =
                if comment.is_empty() { String::new() } else { " ".repeat(26usize.saturating_sub(new.len()).max(1)) };
            return format!("{}{new}{gap}{comment}{}", &text[..at], &text[at + old.len()..]);
        }
        at += line.len();
        if inside && trimmed.starts_with('[') {
            end = Some(at);
        }
    }
    match end {
        Some(at) => format!("{}{key} = {value}{newline}{}", &text[..at], &text[at..]),
        None => format!("{text}{newline}{heading}{newline}{key} = {value}{newline}"),
    }
}

#[derive(Clone, Copy, Debug, PartialEq, Eq, Deserialize)]
#[serde(default, deny_unknown_fields)]
pub struct TopBar {
    pub enabled: bool,
}

impl Default for TopBar {
    fn default() -> Self {
        Self { enabled: true }
    }
}

#[derive(Clone, Copy, Debug, PartialEq, Eq, Deserialize)]
#[serde(default, deny_unknown_fields)]
pub struct Windows {
    pub alt_tab: bool,
    pub dock_previews: bool,
    /// Overview on Win+Tab.
    pub win_tab: bool,
    /// Our own places for windows on Win+arrows.
    pub tiling: bool,
    pub tile_gap: u8,
}

impl Default for Windows {
    fn default() -> Self {
        Self { alt_tab: true, dock_previews: true, win_tab: true, tiling: true, tile_gap: 8 }
    }
}

#[derive(Clone, Copy, Debug, PartialEq, Eq, Deserialize)]
#[serde(default, deny_unknown_fields)]
pub struct Island {
    pub enabled: bool,
}

impl Default for Island {
    fn default() -> Self {
        Self { enabled: true }
    }
}

#[derive(Clone, Debug, PartialEq, Eq, Deserialize)]
#[serde(default, deny_unknown_fields)]
pub struct Search {
    pub hotkey: String,
    /// Where "Search the web" goes; the text is added at the end.
    pub web: String,
    pub clipboard_history: bool,
}

impl Default for Search {
    fn default() -> Self {
        Self { hotkey: "alt+space".into(), web: "https://www.google.com/search?q=".into(), clipboard_history: true }
    }
}

impl Behaviour {
    pub(crate) fn parse(text: &str) -> Result<Self, ConfigError> {
        toml::from_str(text).map_err(|e| ConfigError::toml("config.toml", text, e))
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn shipped_file_equals_the_defaults() {
        assert_eq!(Behaviour::parse(include_str!("../../../assets/defaults/config.toml")), Ok(Behaviour::default()));
        assert_eq!(Behaviour::parse(""), Ok(Behaviour::default()));
    }

    #[test]
    fn values_change_in_place() {
        let shipped = include_str!("../../../assets/defaults/config.toml");
        let changed = with_value(shipped, "cursor", "style", "\"windows\"");
        assert_eq!(Behaviour::parse(&changed).unwrap().cursor.style, CursorStyle::Windows);
        assert_eq!(changed.lines().count(), shipped.lines().count());
        assert_eq!(with_value(&changed, "cursor", "style", "\"cyber\""), shipped);
        for name in ["Hazem", "\u{62D}\u{627}\u{632}\u{645}", r#"a "b" \ # c"#, ""] {
            // Twice, because the second time it replaces what the first one wrote.
            let once = with_value(shipped, "sides", "signature", &quoted(name));
            let twice = with_value(&once, "sides", "signature", &quoted(name));
            for text in [once, twice] {
                assert_eq!(Behaviour::parse(&text).unwrap().sides.signature, name, "{text}");
            }
        }
        let added = with_value(shipped, "sides", "extra", "1");
        assert_eq!(without_value(&added, "sides", "extra"), shipped);
        assert_eq!(without_value(&added, "dock", "extra"), added);
        let old = Behaviour::parse("[corners]\ntop_right = \"mission_control\"").unwrap();
        assert_eq!(old.corners.top_right, Corner::Overview);
        for text in ["", "[cursor]\r\n[dock]\r\nhide = \"never\"", "[dock]\nhide = \"never\""] {
            let changed = with_value(text, "cursor", "style", "\"windows\"");
            assert_eq!(Behaviour::parse(&changed).unwrap().cursor.style, CursorStyle::Windows, "{changed}");
        }
    }

    #[test]
    fn wrong_choice_names_the_line() {
        let e = Behaviour::parse("[cursor]\ncolor = \"red\"").unwrap_err();
        assert_eq!(e.line, Some(2));
        let e = Behaviour::parse("[effects]\nmotion = \"fast\"").unwrap_err();
        assert_eq!(e.line, Some(2));
    }
}
