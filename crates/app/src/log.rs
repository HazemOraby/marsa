//! Plain-text log next to the program (or in the temp folder), flushed line by line so the
//! last entry survives even a hard crash.
use std::fmt::Arguments;
use std::fs::OpenOptions;
use std::io::Write;

const NAME: &str = "marsa-log.txt";

/// Starts over once the log has become large.
pub fn trim() {
    if let Ok(path) = std::env::current_exe().map(|p| p.with_file_name(NAME))
        && std::fs::metadata(&path).is_ok_and(|m| m.len() > 256 * 1024)
    {
        let _ = std::fs::remove_file(path);
    }
}

pub fn line(text: Arguments) {
    let beside = std::env::current_exe().map(|p| p.with_file_name(NAME)).ok();
    for path in beside.into_iter().chain([std::env::temp_dir().join(NAME)]) {
        if let Ok(mut f) = OpenOptions::new().create(true).append(true).open(path) {
            let _ = write!(f, "[{}] {text}\r\n", std::process::id());
            return;
        }
    }
}
