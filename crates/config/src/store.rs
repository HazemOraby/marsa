use crate::{Behaviour, ConfigError, parse_theme, pins};
use marsa_core::style::Style;
use std::path::{Path, PathBuf};
use std::{fs, io};

const DEFAULT_CONFIG: &str = include_str!("../../../assets/defaults/config.toml");
const DEFAULT_THEME: &str = include_str!("../../../assets/defaults/theme.toml");

/// The folder holding both files, and the last good version of each.
pub struct Store {
    dir: PathBuf,
    pub style: Style,
    pub behaviour: Behaviour,
    /// `None` until the file exists for the first time.
    pub pins: Option<Vec<String>>,
    /// Problems in the current files. While not empty, the values above are older.
    pub errors: Vec<ConfigError>,
}

/// The file is locked or half-written by an editor; try again shortly.
pub struct Busy;

impl Store {
    /// Opens the folder, creating the default files on first use.
    pub fn open(dir: PathBuf) -> io::Result<Self> {
        fs::create_dir_all(&dir)?;
        for (name, text) in [("config.toml", DEFAULT_CONFIG), ("theme.toml", DEFAULT_THEME)] {
            let path = dir.join(name);
            if !path.exists() {
                fs::write(path, text)?;
            }
        }
        let style = parse_theme(DEFAULT_THEME).map_err(io::Error::other)?;
        let mut store = Self { dir, style, behaviour: Behaviour::default(), pins: None, errors: vec![] };
        let _ = store.reload(true);
        Ok(store)
    }

    pub fn dir(&self) -> &Path {
        &self.dir
    }

    pub fn theme_path(&self) -> PathBuf {
        self.dir.join("theme.toml")
    }

    /// Reads both files again. A file with an error keeps its previous values.
    /// Unless this is the `last_try`, a file that looks half-written changes nothing.
    pub fn reload(&mut self, last_try: bool) -> Result<(), Busy> {
        let (config, theme) = (self.read("config.toml", last_try)?, self.read("theme.toml", last_try)?);
        let config = config.and_then(|t| Behaviour::parse(&t));
        let theme = theme.and_then(|t| parse_theme(&t));
        let pins = match self.dir.join("pins.toml").exists() {
            true => self.read("pins.toml", last_try)?.and_then(|t| pins::parse(&t)).map(Some),
            false => Ok(None),
        };
        if !last_try && (config.is_err() || theme.is_err() || pins.is_err()) {
            return Err(Busy);
        }
        self.errors.clear();
        match config {
            Ok(b) => self.behaviour = b,
            Err(e) => self.errors.push(e),
        }
        match theme {
            Ok(s) => self.style = s,
            Err(e) => self.errors.push(e),
        }
        match pins {
            Ok(p) => self.pins = p,
            Err(e) => self.errors.push(e),
        }
        Ok(())
    }

    pub fn save_pins(&mut self, pins: Vec<String>) -> io::Result<()> {
        fs::write(self.dir.join("pins.toml"), pins::format(&pins))?;
        self.pins = Some(pins);
        Ok(())
    }

    fn read(&self, name: &str, last_try: bool) -> Result<Result<String, ConfigError>, Busy> {
        match fs::read_to_string(self.dir.join(name)) {
            // Many editors empty the file just before writing it.
            Ok(t) if t.trim().is_empty() && !last_try => Err(Busy),
            Ok(t) => Ok(Ok(t.strip_prefix('\u{feff}').map(str::to_owned).unwrap_or(t))),
            Err(_) if !last_try => Err(Busy),
            Err(e) => Ok(Err(ConfigError { file: name.into(), line: None, message: e.to_string() })),
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn temp(name: &str) -> PathBuf {
        let dir = std::env::temp_dir().join(format!("marsa-config-{}-{name}", std::process::id()));
        let _ = fs::remove_dir_all(&dir);
        dir
    }

    #[test]
    fn broken_theme_keeps_the_last_good_one_and_recovers() {
        let mut s = Store::open(temp("broken")).unwrap();
        assert!(s.errors.is_empty());
        fs::write(s.theme_path(), "\u{feff}[dock]\nicon_size = 60").unwrap();
        assert!(s.reload(false).is_ok());
        assert_eq!(s.style.icon_size, 60.0);

        fs::write(s.theme_path(), "[dock]\nicon_size = ").unwrap();
        assert!(s.reload(false).is_err() && s.errors.is_empty(), "may still be half-written");
        assert!(s.reload(true).is_ok());
        assert_eq!((s.style.icon_size, s.errors.len(), s.errors[0].line), (60.0, 1, Some(2)));

        fs::write(s.theme_path(), "[dock]\nicon_size = 30").unwrap();
        assert!(s.reload(false).is_ok());
        assert!(s.errors.is_empty() && s.style.icon_size == 30.0);
        let _ = fs::remove_dir_all(s.dir());
    }

    #[test]
    fn empty_or_missing_file_is_retried_first() {
        let mut s = Store::open(temp("empty")).unwrap();
        fs::write(s.theme_path(), "").unwrap();
        assert!(s.reload(false).is_err());
        assert!(s.reload(true).is_ok() && s.errors.is_empty());
        fs::remove_file(s.theme_path()).unwrap();
        assert!(s.reload(false).is_err());
        assert!(s.reload(true).is_ok() && s.errors.len() == 1);
        let _ = fs::remove_dir_all(s.dir());
    }
}
