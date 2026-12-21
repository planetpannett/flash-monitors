//! settings.json – the same file and format the earlier GameMonitor used, so existing
//! settings carry straight over. Unknown keys are kept as they are.
use serde::{Deserialize, Deserializer, Serialize};
use serde_json::{Map, Value};
use std::collections::BTreeMap;
use std::time::SystemTime;

pub const FILE: &str = "settings.json";

#[derive(Serialize, Deserialize, Clone, Debug, Default, PartialEq)]
pub struct Game {
    #[serde(default)]
    pub name: String,
    #[serde(default)]
    pub process_name: String,
    #[serde(default)]
    pub path: String,
    #[serde(default, deserialize_with = "monitor_ref")]
    pub monitor: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub folder: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub source: Option<String>,
    /// Steam's app id, for Steam games (used for Steam icons)
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub steam_appid: Option<u32>,
    /// For games also added to Steam as a non-Steam game: Steam's id for that shortcut
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub steam_shortcut: Option<u32>,
    #[serde(flatten)]
    pub extra: Map<String, Value>,
}

#[derive(Serialize, Deserialize, Clone, Debug, Default, PartialEq)]
pub struct KnownDisplay {
    #[serde(default)]
    pub model: Option<String>,
    #[serde(default)]
    pub maker: Option<String>,
    #[serde(default)]
    pub width: i64,
    #[serde(default)]
    pub height: i64,
}

#[derive(Serialize, Deserialize, Clone, Debug, Default, PartialEq)]
pub struct Profile {
    #[serde(default)]
    pub id: String,
    #[serde(default)]
    pub name: String,
}

/// A sound output device: Windows' id for it, and its name (shown while it's unplugged).
#[derive(Serialize, Deserialize, Clone, Debug, Default, PartialEq)]
pub struct AudioDevice {
    #[serde(default)]
    pub id: String,
    #[serde(default)]
    pub name: String,
}

#[derive(Serialize, Deserialize, Clone, Debug, Default, PartialEq)]
pub struct Settings {
    #[serde(default)]
    pub games: Vec<Game>,
    #[serde(default, deserialize_with = "monitor_ref")]
    pub default_monitor: Option<String>,
    #[serde(default, deserialize_with = "monitor_ref")]
    pub game_monitor: Option<String>,
    #[serde(default, deserialize_with = "truthy")]
    pub startup: bool,
    #[serde(default)]
    pub hidden_games: Vec<String>,
    #[serde(default)]
    pub known_displays: BTreeMap<String, KnownDisplay>,
    #[serde(default)]
    pub icue_game_profile: Option<Profile>,
    #[serde(default)]
    pub icue_desktop_profile: Option<Profile>,
    /// Optional Steam Web API key: Steam games then use Steam's icons
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub steam_api_key: Option<String>,
    /// Use your own Steam artwork (Steam's grid folder) for Steam games' icons
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub use_steam_art: Option<bool>,
    /// Games list order: "name" or "added" (the default: the order they were added, newest first)
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub game_sort: Option<String>,
    /// Games list filter: show only games from this launcher (None = all)
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub game_filter: Option<String>,
    /// Sound output to switch to while a game is running
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub game_audio: Option<AudioDevice>,
    /// Sound output to switch back to when the last game closes
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub desktop_audio: Option<AudioDevice>,
    /// Instead of desktop_audio, go back to whatever was the default before the game
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub audio_restore_previous: Option<bool>,
    /// Games list view: "compact", "standard" (default), "large" or "tiles"
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub game_view: Option<String>,
    /// Window theme: "auto" (follow Windows), "light" or "dark" (default)
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub theme: Option<String>,
    /// Write FlashMonitors-crash.log (on unless switched off).
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub crash_log: Option<bool>,
    /// Turn on Windows' Do Not Disturb while a game is running (off unless switched on).
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub dnd_while_gaming: Option<bool>,
    /// Look for newly installed games when the window opens (on unless switched off).
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub check_new_games: Option<bool>,
    /// New games already offered and dismissed (folder keys), so they aren't offered again.
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub seen_new_games: Vec<String>,
    #[serde(flatten)]
    pub extra: Map<String, Value>,
}

/// Monitor references: a hardware id string. Very old settings saved a list position (a
/// number); those become "#idx:N" and are converted by migrate().
fn monitor_ref<'de, D: Deserializer<'de>>(d: D) -> Result<Option<String>, D::Error> {
    Ok(match Value::deserialize(d)? {
        Value::String(s) if !s.is_empty() => Some(s),
        Value::Number(n) => n.as_i64().map(|i| format!("#idx:{i}")),
        _ => None,
    })
}

/// The Python version saved the startup switch as 0/1.
fn truthy<'de, D: Deserializer<'de>>(d: D) -> Result<bool, D::Error> {
    Ok(match Value::deserialize(d)? {
        Value::Bool(b) => b,
        Value::Number(n) => n.as_f64().unwrap_or(0.0) != 0.0,
        Value::String(s) => !s.is_empty() && s != "0",
        _ => false,
    })
}

impl Settings {
    pub fn steam_key(&self) -> Option<&str> {
        self.steam_api_key.as_deref().map(str::trim).filter(|k| !k.is_empty())
    }

    pub fn restore_previous_audio(&self) -> bool {
        self.audio_restore_previous.unwrap_or(false)
    }

    pub fn view(&self) -> &str {
        match self.game_view.as_deref() {
            Some(v @ ("compact" | "large" | "tiles")) => v,
            _ => "standard",
        }
    }

    /// "auto", "light" or "dark" (the default)
    pub fn theme_mode(&self) -> &str {
        match self.theme.as_deref() {
            Some(t @ ("auto" | "light")) => t,
            _ => "dark",
        }
    }

    pub fn sort_by_name(&self) -> bool {
        self.game_sort.as_deref() == Some("name")
    }

    pub fn steam_art_enabled(&self) -> bool {
        self.use_steam_art.unwrap_or(false)
    }

    pub fn crash_log_enabled(&self) -> bool {
        self.crash_log.unwrap_or(true)
    }

    pub fn dnd_enabled(&self) -> bool {
        self.dnd_while_gaming.unwrap_or(false)
    }

    pub fn new_games_check_enabled(&self) -> bool {
        self.check_new_games.unwrap_or(true)
    }

    pub fn profile(&self, which: &str) -> Option<&Profile> {
        let p = if which == "game" { &self.icue_game_profile } else { &self.icue_desktop_profile };
        p.as_ref().filter(|p| !p.id.is_empty())
    }

    /// Display new games are assigned to (falls back to the desktop monitor).
    pub fn game_monitor_or_default(&self) -> Option<String> {
        self.game_monitor.clone().or_else(|| self.default_monitor.clone())
    }
}

/// Read settings.json. A missing file gives defaults; a file that can't be read or parsed
/// (e.g. caught half-written) is an error so callers can keep what they had.
pub fn try_load() -> Result<Settings, String> {
    match std::fs::read(FILE) {
        Ok(bytes) => {
            let text = String::from_utf8_lossy(&bytes);
            let text = text.trim_start_matches('\u{feff}');
            serde_json::from_str(text).map_err(|e| e.to_string())
        }
        Err(e) if e.kind() == std::io::ErrorKind::NotFound => Ok(Settings::default()),
        Err(e) => Err(e.to_string()),
    }
}

pub fn load() -> Settings {
    for _ in 0..5 {
        match try_load() {
            Ok(s) => return s,
            Err(_) => std::thread::sleep(std::time::Duration::from_millis(60)),
        }
    }
    match try_load() {
        Ok(s) => s,
        Err(e) => {
            crate::log::trace(&format!("settings.json could not be read ({e}); using defaults"));
            Settings::default()
        }
    }
}

/// Save settings.json (4-space indent, non-ASCII escaped – exactly like Python's json.dump),
/// via a temporary file so the other Flash Monitors process never reads a half-written file.
pub fn save(s: &Settings) {
    let mut buf = Vec::new();
    let fmt = serde_json::ser::PrettyFormatter::with_indent(b"    ");
    let mut ser = serde_json::Serializer::with_formatter(&mut buf, fmt);
    if s.serialize(&mut ser).is_err() {
        return;
    }
    let text = String::from_utf8_lossy(&buf);
    let mut out = String::with_capacity(text.len() + 16);
    for c in text.chars() {
        if c.is_ascii() {
            out.push(c);
        } else {
            let mut units = [0u16; 2];
            for u in c.encode_utf16(&mut units) {
                out.push_str(&format!("\\u{:04x}", u));
            }
        }
    }
    let tmp = format!("{FILE}.tmp");
    if std::fs::write(&tmp, out.as_bytes()).is_ok() {
        if std::fs::rename(&tmp, FILE).is_err() {
            let _ = std::fs::write(FILE, out.as_bytes());
            let _ = std::fs::remove_file(&tmp);
        }
    }
}

pub fn mtime() -> Option<SystemTime> {
    std::fs::metadata(FILE).and_then(|m| m.modified()).ok()
}

/// Create settings.json if it doesn't exist yet.
pub fn ensure_file() {
    if std::fs::metadata(FILE).is_err() {
        save(&Settings::default());
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn reads_python_settings() {
        let text = r#"{"games": [{"name": "Cyberpunk 2077", "process_name": "Cyberpunk2077.exe",
            "path": "D:\\Games\\x.exe", "monitor": "\\\\?\\display#gsm5b09#5&1&uid4353", "folder": "D:\\Games",
            "source": "Steam"}], "default_monitor": 0, "startup": 1, "hidden_games": ["d:\\vr\\"],
            "known_displays": {"k": {"model": null, "maker": "LG", "width": 2560, "height": 1440}},
            "icue_game_profile": {"id": "{x}", "name": "Gaming"}, "icue_desktop_profile": null, "other": 5}"#;
        let s: Settings = serde_json::from_str(text).unwrap();
        assert_eq!(s.default_monitor.as_deref(), Some("#idx:0"));
        assert!(s.startup);
        assert_eq!(s.games[0].source.as_deref(), Some("Steam"));
        assert_eq!(s.profile("game").unwrap().name, "Gaming");
        assert!(s.profile("desktop").is_none());
        assert_eq!(s.extra.get("other"), Some(&Value::from(5)));
    }
}
