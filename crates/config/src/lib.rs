//! Reads `config.toml` (behaviour) and `theme.toml` (appearance).
//!
//! A file is either accepted completely or rejected with the line that is wrong, so a
//! half-finished edit can never leave the dock in a broken state.
#![forbid(unsafe_code)]
mod behaviour;
mod error;
mod pins;
mod store;
mod theme;
mod watch;

pub use behaviour::{
    Behaviour, Corner, Corners, CursorStyle, Hide, Motion, TaskbarMode, Transparency, quoted, with_value, without_value,
};
pub use error::ConfigError;
pub use store::Store;
pub use theme::{PRESETS, current_preset, next_preset, parse_theme, preset, with_preset};
pub use watch::Watcher;
