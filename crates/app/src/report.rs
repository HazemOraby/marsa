use anyhow::Result;
use std::fmt::Write;

/// Collects pass/fail lines and writes them next to the program.
#[derive(Default)]
pub struct Report {
    checks: Vec<(bool, String)>,
    notes: Vec<String>,
}

impl Report {
    pub fn check(&mut self, ok: bool, text: impl Into<String>) {
        self.checks.push((ok, text.into()));
    }

    pub fn note(&mut self, text: String) {
        self.notes.push(text);
    }

    pub fn save(&self, title: &str, name: &str) -> Result<()> {
        let failed = self.checks.iter().filter(|c| !c.0).count();
        let mut text = format!("{title}\n{}\n\n", "=".repeat(title.len()));
        let verdict = if failed == 0 { "ALL CHECKS PASSED".into() } else { format!("{failed} CHECK(S) FAILED") };
        writeln!(text, "{verdict}\n")?;
        for (ok, line) in &self.checks {
            writeln!(text, "[{}] {line}", if *ok { "PASS" } else { "FAIL" })?;
        }
        writeln!(text)?;
        for note in &self.notes {
            writeln!(text, "{note}")?;
        }
        let text = text.replace('\n', "\r\n");
        // Fall back to the temp folder if the program's own folder is read-only.
        if std::fs::write(std::env::current_exe()?.with_file_name(name), &text).is_err() {
            std::fs::write(std::env::temp_dir().join(name), &text)?;
        }
        Ok(())
    }
}
