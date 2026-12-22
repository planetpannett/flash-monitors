//! settings.json – the same file and format the earlier GameMonitor used, so existing
//! settings carry straight over. Unknown keys are kept as they are.
use serde::{Deserialize, Deserializer, Serialize};
use serde_json::{Map, Value};
use std::collections::BTreeMap;
use std::path::Path;
use std::time::SystemTime;

pub const FILE: &str = "settings.json";
/// The same as settings.json at the last save, for when that gets damaged.
const SECOND_COPY: &str = "settings.backup.json";
const DAMAGED: &str = "settings.damaged.json";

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
    /// Set when settings.json is there but couldn't be opened, so these are only the defaults:
    /// they're never saved over the real ones.
    #[serde(skip)]
    pub not_loaded: Option<String>,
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
            parse(&bytes)
        }
        Err(e) if e.kind() == std::io::ErrorKind::NotFound => Ok(Settings::default()),
        Err(e) => Err(e.to_string()),
    }
}

pub fn load() -> Settings {
    load_from(Path::new(FILE))
}

fn load_from(file: &Path) -> Settings {
    let mut last = String::new();
    for attempt in 0..20 {
        if attempt > 0 {
            std::thread::sleep(std::time::Duration::from_millis(60));
        }
        match std::fs::read(file) {
            Ok(bytes) => match parse(&bytes) {
                Ok(s) => return s,
                // caught half-written, or damaged: a few more tries, then the second copy
                Err(e) if attempt < 5 => last = e,
                Err(e) => return from_damaged(file, &e),
            },
            Err(e) if e.kind() == std::io::ErrorKind::NotFound => return Settings::default(),
            Err(e) => last = e.to_string(),
        }
    }
    crate::log::trace(&format!("settings.json could not be opened ({last}); using defaults, without saving them"));
    Settings { not_loaded: Some(last), ..Default::default() }
}

/// The settings file isn't readable JSON: keep it as settings.damaged.json and carry on with the
/// copy kept at the last save.
fn from_damaged(file: &Path, why: &str) -> Settings {
    let _ = std::fs::copy(file, file.with_file_name(DAMAGED));
    match std::fs::read(file.with_file_name(SECOND_COPY)).ok().and_then(|b| parse(&b).ok()) {
        Some(s) => {
            crate::log::trace(&format!("settings.json is damaged ({why}); using the copy from the last save"));
            s
        }
        None => {
            crate::log::trace(&format!("settings.json is damaged ({why}); starting again (it was kept as {DAMAGED})"));
            Settings::default()
        }
    }
}

fn parse(bytes: &[u8]) -> Result<Settings, String> {
    let text = String::from_utf8_lossy(bytes);
    serde_json::from_str(text.trim_start_matches('\u{feff}')).map_err(|e| e.to_string())
}

/// Save settings.json (4-space indent, non-ASCII escaped – exactly like Python's json.dump),
/// via a temporary file so the other Flash Monitors process never reads a half-written file.
pub fn save(s: &Settings) {
    save_to(s, Path::new(FILE))
}

fn save_to(s: &Settings, file: &Path) {
    if let Some(why) = &s.not_loaded {
        crate::log::trace(&format!("not saving: settings.json couldn't be opened before ({why})"));
        return;
    }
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
    let swap_in = |target: &Path| -> bool {
        let mut tmp = target.as_os_str().to_owned();
        tmp.push(".tmp");
        if std::fs::write(&tmp, out.as_bytes()).is_err() {
            return false;
        }
        // (a file can't be replaced in the moment another program is reading it)
        for _ in 0..10 {
            if std::fs::rename(&tmp, target).is_ok() {
                return true;
            }
            std::thread::sleep(std::time::Duration::from_millis(50));
        }
        let _ = std::fs::remove_file(&tmp);
        false
    };
    if !swap_in(file) {
        crate::log::trace("settings.json couldn't be saved");
        return;
    }
    swap_in(&file.with_file_name(SECOND_COPY));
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

    fn folder(name: &str) -> std::path::PathBuf {
        let d = std::env::temp_dir().join(format!("flash-monitors-{name}-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&d);
        std::fs::create_dir_all(&d).unwrap();
        d
    }

    #[test]
    fn damaged_settings_come_back_from_the_second_copy() {
        let d = folder("damaged");
        let file = d.join("settings.json");
        save_to(&Settings { default_monitor: Some("mine".into()), ..Default::default() }, &file);
        std::fs::write(&file, "{\"games\": [").unwrap();
        assert_eq!(load_from(&file).default_monitor.as_deref(), Some("mine"));
        assert!(d.join(DAMAGED).exists());
        let _ = std::fs::remove_dir_all(&d);
    }

    #[cfg(windows)]
    #[test]
    fn locked_settings_are_never_saved_over() {
        use std::os::windows::fs::OpenOptionsExt;
        let d = folder("locked");
        let file = d.join("settings.json");
        save_to(&Settings { default_monitor: Some("mine".into()), ..Default::default() }, &file);
        let lock = std::fs::OpenOptions::new().read(true).share_mode(0).open(&file).unwrap();
        let mut s = load_from(&file);
        assert!(s.not_loaded.is_some());
        drop(lock);
        s.default_monitor = Some("other".into());
        save_to(&s, &file);
        let s = load_from(&file);
        assert!(s.not_loaded.is_none());
        assert_eq!(s.default_monitor.as_deref(), Some("mine"));
        let _ = std::fs::remove_dir_all(&d);
    }
}
