//! What to show for a search text: a calculation, apps, commands, copied text, the web.
use crate::command::{COMMANDS, Command};
use nucleo_matcher::pattern::{CaseMatching, Normalization, Pattern};
use nucleo_matcher::{Config, Matcher, Utf32Str};
use std::time::{Duration, Instant};

#[derive(Clone, Debug, PartialEq, Eq)]
pub struct AppEntry {
    pub name: String,
    pub path: String,
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub enum Hit {
    Answer(String),
    /// Index into the list of apps.
    App(usize),
    Command(Command),
    /// Index into the clipboard history.
    Clip(usize),
    Web(String),
}

pub const MAX_HITS: usize = 7;

struct Deadline(Instant);
impl fend_core::Interrupt for Deadline {
    fn should_interrupt(&self) -> bool {
        Instant::now() > self.0
    }
}

/// "15% of 80", "5 km to miles", "sqrt(2)". `None` for ordinary words.
pub fn calculate(text: &str) -> Option<String> {
    let text = text.trim().trim_start_matches('=').trim();
    if text.len() > 200 || !text.chars().any(|c| c.is_ascii_digit()) {
        return None;
    }
    let works = text.chars().any(|c| "+-*/^%×÷!(".contains(c)) || text.split_whitespace().count() > 1;
    if !works {
        return None;
    }
    let text = text.replace('×', "*").replace('÷', "/");
    let mut context = fend_core::Context::new();
    // Something like 9^9^9^9 must not freeze the search box.
    let limit = Deadline(Instant::now() + Duration::from_millis(40));
    let result = fend_core::evaluate_with_interrupt(&text, &mut context, &limit).ok()?;
    let answer = result.get_main_result().trim().to_string();
    (!answer.is_empty() && answer != text && answer.len() < 80).then_some(answer)
}

pub struct Searcher {
    matcher: Matcher,
}

impl Default for Searcher {
    fn default() -> Self {
        Self { matcher: Matcher::new(Config::DEFAULT) }
    }
}

impl Searcher {
    /// Best first. `recent` lists app paths, most recently used first.
    pub fn find(&mut self, text: &str, apps: &[AppEntry], recent: &[String], clips: &[String]) -> Vec<Hit> {
        let text = text.trim();
        if text.is_empty() {
            let used = recent.iter().filter_map(|p| apps.iter().position(|a| a.path == *p));
            return used.map(Hit::App).take(MAX_HITS).collect();
        }
        // "clip" lists everything copied, "clip word" filters it.
        if let Some(rest) = text.strip_prefix("clip").filter(|r| r.is_empty() || r.starts_with(' ')) {
            let wanted = rest.trim().to_lowercase();
            let hits = clips.iter().enumerate().filter(|(_, c)| c.to_lowercase().contains(&wanted));
            let hits: Vec<Hit> = hits.map(|(i, _)| Hit::Clip(i)).take(MAX_HITS).collect();
            if !hits.is_empty() {
                return hits;
            }
        }

        let pattern = Pattern::parse(text, CaseMatching::Ignore, Normalization::Smart);
        let mut buffer = vec![];
        let matcher = &mut self.matcher;
        let mut score = |name: &str| pattern.score(Utf32Str::new(name, &mut buffer), matcher);
        let lower = text.to_lowercase();
        let mut found: Vec<(u32, Hit)> = vec![];
        for (i, app) in apps.iter().enumerate() {
            if let Some(mut s) = score(&app.name) {
                s += if app.name.to_lowercase().starts_with(&lower) { 40 } else { 0 };
                // Apps in use win ties, never against a clearly better name.
                s += recent.iter().position(|p| *p == app.path).map_or(0, |n| 24 - n.min(20) as u32);
                found.push((s, Hit::App(i)));
            }
        }
        // Offering to search while searching would be odd.
        for c in COMMANDS.iter().filter(|c| c.command != Command::Search) {
            // A word from the title counts more than a hidden keyword.
            let title = score(c.title);
            let words = score(c.words).map(|s| s / 2);
            if let Some(s) = title.max(words) {
                let starts = c.title.to_lowercase().starts_with(&lower);
                found.push((s + if starts { 30 } else { 0 }, Hit::Command(c.command)));
            }
        }
        found.sort_by_key(|f| std::cmp::Reverse(f.0));

        let mut hits: Vec<Hit> = calculate(text).map(Hit::Answer).into_iter().collect();
        hits.extend(found.into_iter().map(|f| f.1).take(MAX_HITS - 1 - hits.len()));
        hits.push(Hit::Web(text.into()));
        hits
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn apps() -> Vec<AppEntry> {
        ["Visual Studio Code", "Google Chrome", "Notepad", "File Explorer", "Sleep Tracker", "الآلة الحاسبة"]
            .map(|n| AppEntry { name: n.into(), path: n.into() })
            .into()
    }

    fn first(text: &str) -> Hit {
        Searcher::default().find(text, &apps(), &[], &[]).remove(0)
    }

    #[test]
    fn finds_apps_by_initials_parts_and_other_scripts() {
        assert_eq!(first("vsc"), Hit::App(0));
        assert_eq!(first("chr"), Hit::App(1));
        assert_eq!(first("NOTE"), Hit::App(2));
        assert_eq!(first("الحاسبة"), Hit::App(5));
    }

    #[test]
    fn commands_and_web_fallback() {
        assert_eq!(first("shut"), Hit::Command(Command::ShutDown));
        assert_eq!(first("bluetooth"), Hit::Command(Command::ControlCenter));
        assert_eq!(first("zzqqxx"), Hit::Web("zzqqxx".into()));
        assert_eq!(Searcher::default().find("e", &apps(), &[], &[]).len(), MAX_HITS);
    }

    #[test]
    fn calculates_but_leaves_words_alone() {
        assert_eq!(calculate("2+2*3").as_deref(), Some("8"));
        assert!(calculate("5 km to miles").unwrap().contains("3.1"));
        assert_eq!(calculate("15% of 80").as_deref(), Some("12"));
        for no in ["notepad", "2024", "windows 11", "", "1/", "7zip"] {
            assert_eq!(calculate(no), None, "{no}");
        }
        let start = Instant::now();
        calculate("9^9^9^9^9");
        assert!(start.elapsed() < Duration::from_secs(1));
    }

    #[test]
    fn recent_apps_come_first_when_empty_and_break_ties() {
        let recent = ["Notepad".to_string(), "gone".into(), "Google Chrome".into()];
        let mut s = Searcher::default();
        assert_eq!(s.find("", &apps(), &recent, &[]), [Hit::App(2), Hit::App(1)]);
        assert_eq!(s.find("vis", &apps(), &recent, &[])[0], Hit::App(0));
    }

    #[test]
    fn clipboard_history() {
        let clips = ["Hello".to_string(), "world".into()];
        let mut s = Searcher::default();
        assert_eq!(s.find("clip", &apps(), &[], &clips), [Hit::Clip(0), Hit::Clip(1)]);
        assert_eq!(s.find("clip wor", &apps(), &[], &clips), [Hit::Clip(1)]);
        assert!(matches!(s.find("clipper", &apps(), &[], &clips)[..], [Hit::Web(_)]));
    }
}
