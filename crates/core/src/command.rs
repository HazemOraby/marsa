//! Every user-triggerable action. Menus, search and buttons all go through this one list.

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Command {
    ControlCenter,
    Search,
    Overview,
    Settings,
    ToggleCursor,
    Signature,
    ThemeNext,
    ThemeEdit,
    SettingsEdit,
    Autostart,
    ToggleDark,
    Screenshot,
    ShowDesktop,
    WindowsSettings,
    FocusSettings,
    Lock,
    Sleep,
    EmptyBin,
    Restart,
    ShutDown,
    Quit,
}

pub struct CommandInfo {
    pub command: Command,
    /// Stable name used by config files.
    pub name: &'static str,
    pub title: &'static str,
    /// Extra words that find it in search.
    pub words: &'static str,
    /// Loses work or cannot be undone, so search asks for a second Enter.
    pub confirm: bool,
}

const fn info(
    command: Command,
    name: &'static str,
    title: &'static str,
    words: &'static str,
    confirm: bool,
) -> CommandInfo {
    CommandInfo { command, name, title, words, confirm }
}

pub const COMMANDS: &[CommandInfo] = &[
    info(Command::ControlCenter, "control_center.toggle", "Control Center", "volume brightness wifi bluetooth", false),
    info(Command::Search, "search.toggle", "Search", "find spotlight", false),
    info(Command::Overview, "overview.toggle", "Overview", "all windows mission expose", false),
    info(Command::Settings, "settings.open", "Settings", "preferences options colours shortcuts help", false),
    info(Command::Signature, "signature.edit", "Change my signature", "name beside the dock", false),
    info(Command::ToggleCursor, "cursor.toggle", "Cyber or normal mouse pointer", "cursor arrow neon", false),
    info(Command::ThemeNext, "theme.next", "Next theme", "look style glass", false),
    info(Command::ThemeEdit, "theme.edit", "Edit theme.toml", "theme.toml colours sizes", false),
    info(Command::SettingsEdit, "settings.edit", "Edit config.toml", "config.toml preferences", false),
    info(Command::Autostart, "app.autostart", "Start with Windows on or off", "autostart login boot", false),
    info(Command::ToggleDark, "system.dark_mode", "Dark or light mode", "theme night appearance", false),
    info(Command::Screenshot, "system.screenshot", "Take a screenshot", "snip capture", false),
    info(Command::ShowDesktop, "system.show_desktop", "Show desktop", "minimize all", false),
    info(Command::WindowsSettings, "system.settings", "Windows Settings", "preferences control panel", false),
    info(Command::FocusSettings, "system.focus", "Do Not Disturb settings", "focus notifications quiet", false),
    info(Command::Lock, "system.lock", "Lock", "screen", false),
    info(Command::Sleep, "system.sleep", "Sleep", "suspend", true),
    info(Command::EmptyBin, "system.empty_bin", "Empty Recycle Bin", "trash delete", true),
    info(Command::Restart, "system.restart", "Restart", "reboot", true),
    info(Command::ShutDown, "system.shut_down", "Shut down", "power off", true),
    info(Command::Quit, "app.quit", "Quit Marsa", "exit close dock shell", false),
];

/// The few that belong in the dock's own menu.
pub const DOCK_MENU: &[Command] =
    &[Command::Settings, Command::ControlCenter, Command::Search, Command::Overview, Command::ThemeNext, Command::Quit];

pub fn get(command: Command) -> &'static CommandInfo {
    COMMANDS.iter().find(|c| c.command == command).expect("every command is listed")
}

pub fn by_name(name: &str) -> Option<Command> {
    COMMANDS.iter().find(|c| c.name == name).map(|c| c.command)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn names_are_unique_and_resolve() {
        for c in COMMANDS {
            assert_eq!(by_name(c.name), Some(c.command));
            assert_eq!(COMMANDS.iter().filter(|o| o.name == c.name || o.command == c.command).count(), 1);
        }
        assert_eq!(by_name("nope"), None);
        assert!(DOCK_MENU.iter().all(|c| !get(*c).title.is_empty()));
    }
}
