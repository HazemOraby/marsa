use notify::{Event, EventKind, RecommendedWatcher, RecursiveMode, Watcher as _};
use std::path::Path;

/// Calls back, on its own thread, whenever a `.toml` file in the folder changes.
/// The thread sleeps in between.
pub struct Watcher {
    _inner: RecommendedWatcher,
}

impl Watcher {
    pub fn new(dir: &Path, changed: impl Fn() + Send + 'static) -> notify::Result<Self> {
        let mut inner = notify::recommended_watcher(move |event: notify::Result<Event>| {
            let relevant = match event {
                Ok(e) => {
                    !matches!(e.kind, EventKind::Access(_))
                        && e.paths.iter().any(|p| p.extension().is_some_and(|x| x == "toml"))
                }
                // Events may have been lost, so check the files to be safe.
                Err(_) => true,
            };
            if relevant {
                changed();
            }
        })?;
        // The folder rather than the files: many editors replace a file instead of editing it.
        inner.watch(dir, RecursiveMode::NonRecursive)?;
        Ok(Self { _inner: inner })
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::sync::mpsc;
    use std::time::Duration;

    #[test]
    fn sees_edits_and_replacements() {
        let dir = std::env::temp_dir().join(format!("shell-watch-{}", std::process::id()));
        std::fs::create_dir_all(&dir).unwrap();
        let (tx, rx) = mpsc::channel();
        let _watcher = Watcher::new(&dir, move || tx.send(()).unwrap_or_default()).unwrap();
        let wait = || rx.recv_timeout(Duration::from_secs(5)).is_ok();
        std::fs::write(dir.join("theme.toml"), "a").unwrap();
        assert!(wait());
        std::thread::sleep(Duration::from_millis(200));
        while rx.try_recv().is_ok() {}
        std::fs::write(dir.join("other.tmp"), "b").unwrap();
        assert!(rx.recv_timeout(Duration::from_millis(300)).is_err());
        std::fs::rename(dir.join("other.tmp"), dir.join("theme.toml")).unwrap();
        assert!(wait());
        let _ = std::fs::remove_dir_all(&dir);
    }
}
