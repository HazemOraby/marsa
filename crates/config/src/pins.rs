//! `pins.toml`: the apps that always stay in the dock. Written by the dock itself.
use crate::ConfigError;
use serde::Deserialize;

#[derive(Deserialize)]
#[serde(deny_unknown_fields)]
struct File {
    pinned: Vec<String>,
}

pub fn parse(text: &str) -> Result<Vec<String>, ConfigError> {
    toml::from_str::<File>(text).map(|f| f.pinned).map_err(|e| ConfigError::toml("pins.toml", text, e))
}

pub fn format(pins: &[String]) -> String {
    let mut text = String::from(
        "# Apps in the dock, in order: a shortcut, a program, or shell:AppsFolder\\<app id>.\n\
         # Right-click an icon in the dock to pin or unpin it.\npinned = [\n",
    );
    for pin in pins {
        text += &format!("    \"{}\",\n", pin.replace('\\', "\\\\").replace('"', "\\\""));
    }
    text + "]\n"
}

#[cfg(test)]
mod tests {
    #[test]
    fn paths_survive_a_round_trip() {
        let pins: Vec<String> =
            [r"C:\Users\Ü n\App's.lnk", r"shell:AppsFolder\a_b!c", "ملف.lnk"].map(String::from).into();
        assert_eq!(super::parse(&super::format(&pins)), Ok(pins));
        assert_eq!(super::parse(&super::format(&[])), Ok(vec![]));
    }
}
