// ABOUTME: The optional TOML configuration file.
// ABOUTME: Read on startup and written with defaults the first time libvirt-top runs.

use std::fmt;
use std::fs;
use std::path::Path;

use ratatui::crossterm::event::KeyCode;
use ratatui::style::Color;
use serde::{Deserialize, Serialize};

/// The file libvirt-top writes when it runs for the first time.
const DEFAULT_FILE: &str = r##"# libvirt-top configuration
#
# Every value is optional: delete a line to go back to the default.
# Command line flags win over this file.

# Update interval in milliseconds.
interval_ms = 1000

# libvirt connection URI.
uri = "qemu:///system"

# Read /proc/meminfo through the guest agent for the VMs on the screen, so the
# devices panel shows the guest's own memory and swap. Needs a read-write
# connection.
guest_meminfo = false

# How often the meminfo of the VMs on the screen is read, in milliseconds.
# Each read is a round trip to the guest agent.
guest_meminfo_ms = 10000

# Show an icon of the operating system before the name of a VM. The icons need
# a Nerd Font in the terminal.
os_icons = true

[keymap]
quit = "q"
help = "h"
filter = "/"
confirm = "y"
up = "k"
down = "j"
inspect = "i"
connect = "c"
event_search = "#"
next_panel = "Tab"
previous_panel = "BackTab"
toggle_events = "\\"
grow_events = "="
shrink_events = "-"
widen_list = ">"
narrow_list = "<"
grow_top = "]"
shrink_top = "["
reset_sizes = "r"
redraw = "f"
mouse = "m"
clear_sort = "0"

[colors]
# The borders of the panel the keys act on.
focus = "lightmagenta"
# Column headings and titles.
header = "cyan"
# The background of the selected row. Keep it light: the row is drawn in
# black on it.
highlight = "lightblue"
running = "green"
paused = "yellow"
stopped = "darkgray"
# Errors and the disks.
error = "red"
# The problems libvirt-top logs in the events panel, and the writes.
warning = "208"
# Host names, and the reads.
host = "lightblue"
# VM names.
name = "lightgreen"
# The vCPU count, the swap and the network.
value = "magenta"
# The beginnings of the memory column.
label = "lightgray"
dim = "darkgray"
"##;

/// Something went wrong with the configuration file.
#[derive(Debug)]
pub enum ConfigError {
    /// The file could not be read or written.
    Io(std::io::Error),
    /// The file is not valid TOML, or has a value of the wrong type.
    Parse(String),
    /// The file is valid TOML but a value does not make sense.
    Invalid(String),
}

impl fmt::Display for ConfigError {
    fn fmt(&self, formatter: &mut fmt::Formatter<'_>) -> fmt::Result {
        match self {
            Self::Io(error) => write!(formatter, "{error}"),
            Self::Parse(message) => write!(formatter, "invalid configuration: {message}"),
            Self::Invalid(message) => write!(formatter, "invalid configuration: {message}"),
        }
    }
}

impl std::error::Error for ConfigError {}

/// The configuration of one libvirt-top run.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(default, deny_unknown_fields)]
pub struct Config {
    /// Update interval in milliseconds.
    pub interval_ms: u64,
    /// libvirt connection URI.
    pub uri: String,
    /// Read /proc/meminfo through the guest agent for the VMs on the screen.
    pub guest_meminfo: bool,
    /// How often that meminfo is read, in milliseconds.
    pub guest_meminfo_ms: u64,
    /// Show an icon of the operating system, which needs a Nerd Font.
    pub os_icons: bool,
    /// Key bindings.
    pub keymap: Keymap,
    /// Colours.
    pub colors: Colors,
}

impl Default for Config {
    fn default() -> Self {
        Self {
            interval_ms: 1000,
            uri: "qemu:///system".to_string(),
            guest_meminfo: false,
            guest_meminfo_ms: 10_000,
            os_icons: true,
            keymap: Keymap::default(),
            colors: Colors::default(),
        }
    }
}

impl Config {
    /// Read the configuration, or write the default file when it is missing.
    pub fn load_or_create(path: &Path) -> Result<Self, ConfigError> {
        if path.exists() {
            Self::load(path)
        } else {
            let config = Self::default();
            config.write_default(path)?;
            Ok(config)
        }
    }

    /// Read the configuration from a file.
    pub fn load(path: &Path) -> Result<Self, ConfigError> {
        let text = fs::read_to_string(path).map_err(ConfigError::Io)?;
        let config: Self =
            toml::from_str(&text).map_err(|error| ConfigError::Parse(error.to_string()))?;
        config.validate()?;
        Ok(config)
    }

    /// Write the default configuration file, with comments.
    pub fn write_default(&self, path: &Path) -> Result<(), ConfigError> {
        if let Some(parent) = path.parent() {
            fs::create_dir_all(parent).map_err(ConfigError::Io)?;
        }
        fs::write(path, DEFAULT_FILE).map_err(ConfigError::Io)
    }

    /// Check that every value makes sense.
    fn validate(&self) -> Result<(), ConfigError> {
        if self.interval_ms == 0 {
            return Err(ConfigError::Invalid(
                "interval_ms must be above 0".to_string(),
            ));
        }
        if self.guest_meminfo_ms == 0 {
            return Err(ConfigError::Invalid(
                "guest_meminfo_ms must be above 0".to_string(),
            ));
        }
        self.keymap.validate()?;
        for (name, spec) in self.colors.specs() {
            if spec.parse::<Color>().is_err() {
                return Err(ConfigError::Invalid(format!(
                    "{name} is not a colour: {spec}"
                )));
            }
        }
        Ok(())
    }
}

/// The key bindings of the UI.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(default, deny_unknown_fields)]
pub struct Keymap {
    /// Leave libvirt-top.
    pub quit: String,
    /// Open the help popup.
    pub help: String,
    /// Open the filter bar.
    pub filter: String,
    /// Confirm a command.
    pub confirm: String,
    /// Move up in the list of the panel.
    pub up: String,
    /// Move down in the list of the panel.
    pub down: String,
    /// Show the domain XML of the selected VM.
    pub inspect: String,
    /// Connect to the screen or the console of the selected VM.
    pub connect: String,
    /// Search the events.
    pub event_search: String,
    /// Select the next panel.
    pub next_panel: String,
    /// Select the previous panel.
    pub previous_panel: String,
    /// Show or hide the events panel.
    pub toggle_events: String,
    /// Make the events panel taller.
    pub grow_events: String,
    /// Make the events panel shorter.
    pub shrink_events: String,
    /// Make the VM list wider.
    pub widen_list: String,
    /// Make the VM list narrower.
    pub narrow_list: String,
    /// Make the VM list and the panels beside it taller.
    pub grow_top: String,
    /// Make the VM list and the panels beside it shorter.
    pub shrink_top: String,
    /// Give every panel its own size again.
    pub reset_sizes: String,
    /// Redraw the screen.
    pub redraw: String,
    /// Turn mouse capture on or off.
    pub mouse: String,
    /// Stop sorting.
    pub clear_sort: String,
}

impl Default for Keymap {
    fn default() -> Self {
        Self {
            quit: "q".to_string(),
            help: "h".to_string(),
            filter: "/".to_string(),
            confirm: "y".to_string(),
            up: "k".to_string(),
            down: "j".to_string(),
            inspect: "i".to_string(),
            connect: "c".to_string(),
            event_search: "#".to_string(),
            next_panel: "Tab".to_string(),
            previous_panel: "BackTab".to_string(),
            toggle_events: "\\".to_string(),
            grow_events: "=".to_string(),
            shrink_events: "-".to_string(),
            widen_list: ">".to_string(),
            narrow_list: "<".to_string(),
            grow_top: "]".to_string(),
            shrink_top: "[".to_string(),
            reset_sizes: "r".to_string(),
            redraw: "f".to_string(),
            mouse: "m".to_string(),
            clear_sort: "0".to_string(),
        }
    }
}

impl Keymap {
    /// Check that every binding makes sense.
    ///
    /// A key can only do one thing, and the digits one to eight sort the VM
    /// list, so they are not free for anything else.
    fn validate(&self) -> Result<(), ConfigError> {
        let mut seen: Vec<(&'static str, &str)> = Vec::new();

        for (name, spec) in self.specs() {
            if parse_key(spec).is_none() {
                return Err(ConfigError::Invalid(format!("{name} is not a key: {spec}")));
            }
            if spec.len() == 1 && matches!(spec.chars().next(), Some('1'..='8')) {
                return Err(ConfigError::Invalid(format!(
                    "{name} is {spec}, which sorts the VM list"
                )));
            }
            if let Some((other, _)) = seen.iter().find(|(_, other)| *other == spec) {
                return Err(ConfigError::Invalid(format!(
                    "{name} and {other} are both {spec}"
                )));
            }
            seen.push((name, spec));
        }

        Ok(())
    }

    /// Every binding with its name, for validation and error messages.
    pub fn specs(&self) -> Vec<(&'static str, &str)> {
        vec![
            ("quit", &self.quit),
            ("help", &self.help),
            ("filter", &self.filter),
            ("confirm", &self.confirm),
            ("up", &self.up),
            ("down", &self.down),
            ("inspect", &self.inspect),
            ("connect", &self.connect),
            ("event_search", &self.event_search),
            ("next_panel", &self.next_panel),
            ("previous_panel", &self.previous_panel),
            ("toggle_events", &self.toggle_events),
            ("grow_events", &self.grow_events),
            ("shrink_events", &self.shrink_events),
            ("widen_list", &self.widen_list),
            ("narrow_list", &self.narrow_list),
            ("grow_top", &self.grow_top),
            ("shrink_top", &self.shrink_top),
            ("reset_sizes", &self.reset_sizes),
            ("redraw", &self.redraw),
            ("mouse", &self.mouse),
            ("clear_sort", &self.clear_sort),
        ]
    }
}

/// The colours of the UI.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(default, deny_unknown_fields)]
pub struct Colors {
    /// The borders of the panel the keys act on.
    pub focus: String,
    /// Column headings and titles.
    pub header: String,
    /// The background of the selected row, which is drawn in black on it.
    pub highlight: String,
    /// A running domain.
    pub running: String,
    /// A paused domain.
    pub paused: String,
    /// A domain that is not running.
    pub stopped: String,
    /// Errors, and the disks.
    pub error: String,
    /// The problems libvirt-top logs in the events panel, and the writes.
    pub warning: String,
    /// Host names, and the reads.
    pub host: String,
    /// VM names.
    pub name: String,
    /// The vCPU count, the swap and the network.
    pub value: String,
    /// The beginnings of the memory column.
    pub label: String,
    /// Everything that is not important.
    pub dim: String,
}

impl Default for Colors {
    fn default() -> Self {
        Self {
            // A light background for the selected row: every colour of the
            // text stays readable on it, in a dark and in a light terminal.
            focus: "lightmagenta".to_string(),
            header: "cyan".to_string(),
            highlight: "lightblue".to_string(),
            running: "green".to_string(),
            paused: "yellow".to_string(),
            stopped: "darkgray".to_string(),
            error: "red".to_string(),
            warning: "208".to_string(),
            host: "lightblue".to_string(),
            name: "lightgreen".to_string(),
            value: "magenta".to_string(),
            label: "lightgray".to_string(),
            dim: "darkgray".to_string(),
        }
    }
}

impl Colors {
    /// Every colour with its name, for validation and error messages.
    pub fn specs(&self) -> Vec<(&'static str, &str)> {
        vec![
            ("focus", &self.focus),
            ("header", &self.header),
            ("highlight", &self.highlight),
            ("running", &self.running),
            ("paused", &self.paused),
            ("stopped", &self.stopped),
            ("error", &self.error),
            ("warning", &self.warning),
            ("host", &self.host),
            ("name", &self.name),
            ("value", &self.value),
            ("label", &self.label),
            ("dim", &self.dim),
        ]
    }

    /// One colour, or the default when the name is unknown.
    pub fn color(&self, name: &str) -> Color {
        let spec = match name {
            "focus" => &self.focus,
            "header" => &self.header,
            "highlight" => &self.highlight,
            "running" => &self.running,
            "paused" => &self.paused,
            "stopped" => &self.stopped,
            "error" => &self.error,
            "warning" => &self.warning,
            "host" => &self.host,
            "name" => &self.name,
            "value" => &self.value,
            "label" => &self.label,
            _ => &self.dim,
        };
        spec.parse::<Color>().unwrap_or(Color::DarkGray)
    }
}

/// Turn a key name into a key code: a single character or a named key.
pub fn parse_key(spec: &str) -> Option<KeyCode> {
    match spec {
        "Tab" => Some(KeyCode::Tab),
        "BackTab" => Some(KeyCode::BackTab),
        "Enter" => Some(KeyCode::Enter),
        "Esc" | "Escape" => Some(KeyCode::Esc),
        "Space" => Some(KeyCode::Char(' ')),
        "Up" => Some(KeyCode::Up),
        "Down" => Some(KeyCode::Down),
        "Left" => Some(KeyCode::Left),
        "Right" => Some(KeyCode::Right),
        "Home" => Some(KeyCode::Home),
        "End" => Some(KeyCode::End),
        "PageUp" => Some(KeyCode::PageUp),
        "PageDown" => Some(KeyCode::PageDown),
        "Delete" => Some(KeyCode::Delete),
        "Insert" => Some(KeyCode::Insert),
        "F1" => Some(KeyCode::F(1)),
        "F2" => Some(KeyCode::F(2)),
        "F3" => Some(KeyCode::F(3)),
        "F4" => Some(KeyCode::F(4)),
        "F5" => Some(KeyCode::F(5)),
        "F6" => Some(KeyCode::F(6)),
        "F7" => Some(KeyCode::F(7)),
        "F8" => Some(KeyCode::F(8)),
        "F9" => Some(KeyCode::F(9)),
        "F10" => Some(KeyCode::F(10)),
        "F11" => Some(KeyCode::F(11)),
        "F12" => Some(KeyCode::F(12)),
        other => {
            let mut chars = other.chars();
            let first = chars.next()?;
            if chars.next().is_some() {
                return None;
            }
            Some(KeyCode::Char(first))
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::path::PathBuf;

    /// A directory that goes away with the test.
    struct TempDir(PathBuf);

    impl TempDir {
        fn new(name: &str) -> Self {
            let path = std::env::temp_dir()
                .join(format!("libvirt-top-config-{name}-{}", std::process::id()));
            let _ = fs::remove_dir_all(&path);
            fs::create_dir_all(&path).expect("create temp dir");
            Self(path)
        }

        fn file(&self, name: &str) -> PathBuf {
            self.0.join(name)
        }
    }

    impl Drop for TempDir {
        fn drop(&mut self) {
            let _ = fs::remove_dir_all(&self.0);
        }
    }

    #[test]
    fn a_missing_file_is_written_with_the_defaults() {
        let dir = TempDir::new("missing");
        let path = dir.file("libvirt-top/config.toml");

        let config = Config::load_or_create(&path).expect("load or create");

        assert_eq!(config, Config::default());
        assert!(path.exists(), "the default file was not written");
    }

    #[test]
    fn the_written_file_reads_back_as_the_defaults() {
        let dir = TempDir::new("roundtrip");
        let path = dir.file("config.toml");

        Config::load_or_create(&path).expect("load or create");
        let config = Config::load(&path).expect("load");

        assert_eq!(config.interval_ms, 1000);
        assert_eq!(config.uri, "qemu:///system");
        assert!(!config.guest_meminfo);
        assert_eq!(config.guest_meminfo_ms, 10_000);
        assert_eq!(config.keymap.quit, "q");
        assert_eq!(config.colors.header, "cyan");
        assert_eq!(config.colors.highlight, "lightblue");
    }

    #[test]
    fn an_existing_file_is_not_overwritten() {
        let dir = TempDir::new("existing");
        let path = dir.file("config.toml");
        fs::write(&path, "interval_ms = 250\n").expect("write config");

        let config = Config::load_or_create(&path).expect("load or create");

        assert_eq!(config.interval_ms, 250);
        assert_eq!(
            fs::read_to_string(&path).expect("read config"),
            "interval_ms = 250\n"
        );
    }

    #[test]
    fn an_unknown_field_is_an_error() {
        let dir = TempDir::new("unknown");
        let path = dir.file("config.toml");
        fs::write(&path, "interval = 250\n").expect("write config");

        let error = Config::load(&path).expect_err("must fail");

        assert!(matches!(error, ConfigError::Parse(_)), "{error:?}");
    }

    #[test]
    fn a_zero_interval_is_an_error() {
        let dir = TempDir::new("zero");
        let path = dir.file("config.toml");
        fs::write(&path, "interval_ms = 0\n").expect("write config");

        let error = Config::load(&path).expect_err("must fail");

        assert!(matches!(error, ConfigError::Invalid(_)), "{error:?}");
    }

    #[test]
    fn a_zero_guest_meminfo_interval_is_an_error() {
        let dir = TempDir::new("zero-meminfo");
        let path = dir.file("config.toml");
        fs::write(&path, "guest_meminfo_ms = 0\n").expect("write config");

        let error = Config::load(&path).expect_err("must fail");

        assert!(matches!(error, ConfigError::Invalid(_)), "{error:?}");
    }

    #[test]
    fn the_guest_meminfo_option_is_read() {
        let dir = TempDir::new("meminfo");
        let path = dir.file("config.toml");
        fs::write(&path, "guest_meminfo = true\nguest_meminfo_ms = 5000\n").expect("write config");

        let config = Config::load(&path).expect("load");

        assert!(config.guest_meminfo);
        assert_eq!(config.guest_meminfo_ms, 5000);
    }

    #[test]
    fn an_unknown_colour_is_an_error() {
        let dir = TempDir::new("colour");
        let path = dir.file("config.toml");
        fs::write(&path, "[colors]\nheader = \"puce\"\n").expect("write config");

        let error = Config::load(&path).expect_err("must fail");

        assert!(matches!(error, ConfigError::Invalid(_)), "{error:?}");
    }

    #[test]
    fn an_unknown_key_is_an_error() {
        let dir = TempDir::new("key");
        let path = dir.file("config.toml");
        fs::write(&path, "[keymap]\nquit = \"ctrl+q\"\n").expect("write config");

        let error = Config::load(&path).expect_err("must fail");

        assert!(matches!(error, ConfigError::Invalid(_)), "{error:?}");
    }

    #[test]
    fn a_digit_that_sorts_is_not_a_key() {
        let dir = TempDir::new("digit");
        let path = dir.file("config.toml");
        fs::write(&path, "[keymap]\nquit = \"8\"\n").expect("write config");

        let error = Config::load(&path).expect_err("must fail");

        assert!(matches!(error, ConfigError::Invalid(_)), "{error:?}");
    }

    #[test]
    fn keys_are_parsed_from_names_and_characters() {
        assert_eq!(parse_key("q"), Some(KeyCode::Char('q')));
        assert_eq!(parse_key("Tab"), Some(KeyCode::Tab));
        assert_eq!(parse_key("BackTab"), Some(KeyCode::BackTab));
        assert_eq!(parse_key("F1"), Some(KeyCode::F(1)));
        assert_eq!(parse_key("ctrl+q"), None);
        assert_eq!(parse_key(""), None);
    }

    #[test]
    fn colours_fall_back_to_grey_when_unknown() {
        let colors = Colors::default();
        assert_eq!(colors.color("header"), Color::Cyan);
        assert_eq!(colors.color("running"), Color::Green);
        assert_eq!(colors.color("nonsense"), Color::DarkGray);
    }

    #[test]
    fn the_default_colours_are_all_colours() {
        // An unknown name only falls back to grey at draw time, so a typo
        // in a default would look like a colour that was never set.
        for (name, spec) in Colors::default().specs() {
            assert!(
                spec.parse::<Color>().is_ok(),
                "the default {name} is not a colour: {spec}"
            );
        }
    }

    #[test]
    fn the_colours_of_the_default_file_are_the_defaults() {
        // The file a first run writes has to say the same as the program,
        // or a host that edits one colour gets the others mixed in.
        let dir = TempDir::new("defaults");
        let path = dir.file("config.toml");
        Config::load_or_create(&path).expect("load or create");

        let written = fs::read_to_string(&path).expect("read config");

        for (name, spec) in Colors::default().specs() {
            assert!(
                written.contains(&format!("{name} = \"{spec}\"")),
                "the default file does not set {name} to {spec}:\n{written}"
            );
        }
    }

    #[test]
    fn the_warning_colour_is_orange() {
        assert_eq!(Colors::default().color("warning"), Color::Indexed(208));
    }

    #[test]
    fn an_unknown_warning_colour_is_an_error() {
        let dir = TempDir::new("warning");
        let path = dir.file("config.toml");
        fs::write(&path, "[colors]\nwarning = \"darkorange\"\n").expect("write config");

        let error = Config::load(&path).expect_err("must fail");

        assert!(matches!(error, ConfigError::Invalid(_)), "{error:?}");
    }
}
