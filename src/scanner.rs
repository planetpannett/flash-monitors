//! Find installed games from Steam, Epic Games (old and new launcher), GOG, EA app, Ubisoft Connect,
//! Battle.net, Xbox, Rockstar Games Launcher, Amazon Games and Heroic / Legendary.
//!
//! Where the launcher doesn't record the game's executable, `guess_exe()` picks the most
//! likely one from the install folder. Games added from a scan are also matched by folder,
//! so a wrong guess still works.
use crate::paths;
use regex::Regex;
use std::collections::{HashMap, HashSet};
use std::path::{Path, PathBuf};
use std::sync::OnceLock;
use winreg::enums::*;
use winreg::types::FromRegValue;
use winreg::RegKey;

#[derive(Clone, Debug)]
pub struct Found {
    pub name: String,
    pub folder: String,
    pub exe: String,
    pub source: String,
    /// Steam's app id (Steam games only)
    pub steam_appid: Option<u32>,
}

struct Candidate {
    name: String,
    folder: String,
    exe: Option<String>,
    hint: Option<String>,
    source: &'static str,
    steam_appid: Option<u32>,
}

// --------------------------------------------------------------------------- helpers

fn is_dir(p: &str) -> bool {
    !p.is_empty() && Path::new(p).is_dir()
}

fn is_file(p: &str) -> bool {
    !p.is_empty() && Path::new(p).is_file()
}

fn join(a: &str, b: &str) -> String {
    PathBuf::from(a).join(b).to_string_lossy().into_owned()
}

fn base_name(folder: &str) -> String {
    paths::file_name(folder.trim_end_matches(['\\', '/']))
}

#[derive(Clone, Copy, PartialEq, Eq, Hash)]
enum Hive {
    Machine,
    User,
}
use Hive::{Machine, User};

fn open(hive: Hive, path: &str, view: u32) -> Option<RegKey> {
    let root = match hive {
        Machine => RegKey::predef(HKEY_LOCAL_MACHINE),
        User => RegKey::predef(HKEY_CURRENT_USER),
    };
    root.open_subkey_with_flags(path, KEY_READ | view).ok()
}

/// {name: value} for the string values of a registry key ({} if it doesn't exist).
fn reg_values(hive: Hive, path: &str, view: u32) -> HashMap<String, String> {
    let mut out = HashMap::new();
    if let Some(key) = open(hive, path, view) {
        for (name, value) in key.enum_values().flatten() {
            if let Ok(s) = String::from_reg_value(&value) {
                out.insert(name, s.trim_end_matches('\0').to_string());
            }
        }
    }
    out
}

fn reg_subkeys(hive: Hive, path: &str, view: u32) -> Vec<String> {
    open(hive, path, view).map(|k| k.enum_keys().flatten().collect()).unwrap_or_default()
}

const VIEWS: [u32; 2] = [KEY_WOW64_32KEY, KEY_WOW64_64KEY];

/// All programs in Windows' "Installed apps" list (both registry views, machine + user).
fn uninstall_entries() -> Vec<HashMap<String, String>> {
    let root = "SOFTWARE\\Microsoft\\Windows\\CurrentVersion\\Uninstall";
    let mut seen = HashSet::new();
    let mut out = Vec::new();
    for hive in [Machine, User] {
        for view in VIEWS {
            for sub in reg_subkeys(hive, root, view) {
                if !seen.insert((hive, sub.clone())) {
                    continue;
                }
                let mut vals = reg_values(hive, &format!("{root}\\{sub}"), view);
                if !vals.is_empty() {
                    vals.insert("_key".into(), sub);
                    out.push(vals);
                }
            }
        }
    }
    out
}

/// "\"C:\Games\X\x.exe\",0" -> "C:\Games\X\x.exe" if it's an .exe that exists.
fn icon_exe(display_icon: Option<&String>) -> Option<String> {
    let s = display_icon?;
    let p = s.split(',').next().unwrap_or("").trim().trim_matches('"').to_string();
    (p.to_lowercase().ends_with(".exe") && is_file(&p)).then_some(p)
}

// --------------------------------------------------------------------------- exe guessing

fn bad_name() -> &'static Regex {
    static RE: OnceLock<Regex> = OnceLock::new();
    RE.get_or_init(|| {
        Regex::new(concat!(
            r"(?i)(unins|uninstall|setup|install|redist|vcredist|vc_redist|dxsetup|directx|dotnet|ndp\d|",
            r"crash|report|bugsplat|sentry|easyanticheat|eac_|battleye|beservice|be_service|",
            r"prereq|ue4prereq|ueprereq|cefprocess|cefsharp|webhelper|helper|updater|update|patcher|",
            r"touchup|cleanup|activation|register|uplay|ubisoftconnect|^origin$|eadesktop|",
            r"dedicated|server|editor|sdk|tool|config|settings|benchmark|unitycrashhandler|",
            r"quicksfv|dowser|vrmonitor)"
        ))
        .unwrap()
    })
}

fn bad_dir() -> &'static Regex {
    static RE: OnceLock<Regex> = OnceLock::new();
    RE.get_or_init(|| {
        Regex::new(concat!(
            r"(?i)(^|[\\/])(_commonredist|commonredist|redist|redistributables?|__installer|installer|directx|",
            r"support|easyanticheat|battleye|prereqs?|thirdparty|third_party|dotnet|vcredist|tools?|",
            r"_steamworks|steamworks shared|crashreport\w*|engine[\\/]binaries[\\/]thirdparty)([\\/]|$)"
        ))
        .unwrap()
    })
}

fn simplify(s: &str) -> String {
    s.to_lowercase().chars().filter(|c| c.is_ascii_alphanumeric()).collect()
}

/// Pick the most likely game executable inside `folder`.
pub fn guess_exe(folder: &str, game_name: &str, hint: Option<&str>) -> Option<String> {
    const MAX_DEPTH: usize = 4;
    if !is_dir(folder) {
        return None;
    }
    if let Some(h) = hint {
        if is_file(h) && !bad_name().is_match(&paths::file_name(h)) {
            return Some(h.to_string());
        }
    }
    let want = simplify(game_name);
    let mut best: Option<(String, f64)> = None;

    // breadth of os.walk, top-down: (dir, path relative to folder, depth)
    let mut stack: Vec<(PathBuf, String, usize)> = vec![(PathBuf::from(folder), String::new(), 0)];
    while let Some((dir, rel, depth)) = stack.pop() {
        if !rel.is_empty() && bad_dir().is_match(&rel) {
            continue;
        }
        let Ok(rd) = std::fs::read_dir(&dir) else { continue };
        let mut entries: Vec<_> = rd.flatten().collect();
        entries.sort_by_key(|e| e.file_name());
        let mut subdirs = Vec::new();
        for e in entries {
            let Ok(ft) = e.file_type() else { continue };
            let fname = e.file_name().to_string_lossy().into_owned();
            if ft.is_dir() {
                if depth < MAX_DEPTH {
                    let r = if rel.is_empty() { fname.clone() } else { format!("{rel}\\{fname}") };
                    subdirs.push((e.path(), r, depth + 1));
                }
                continue;
            }
            if !fname.to_lowercase().ends_with(".exe") {
                continue;
            }
            let stem = &fname[..fname.len() - 4];
            if bad_name().is_match(stem) {
                continue;
            }
            let Ok(meta) = e.metadata() else { continue };
            let size = meta.len() as f64;
            let s = simplify(stem);
            let mut score = 0.0;
            if s.contains("shipping") {
                score += 60.0; // Unreal: the real game process
            }
            if !want.is_empty() && !s.is_empty() && (want.contains(&s) || s.contains(&want)) {
                score += 40.0;
            }
            if s.ends_with("win64") || s.contains("x64") || s.contains("dx12") {
                score += 10.0;
            }
            if s.contains("launcher") {
                score -= 25.0; // launcher stubs start the real game
            }
            score -= depth as f64 * 3.0;
            score += (size / (1024.0 * 1024.0)).min(200.0) / 10.0; // bigger is usually the game
            if best.as_ref().map(|(_, b)| score > *b).unwrap_or(true) {
                best = Some((e.path().to_string_lossy().into_owned(), score));
            }
        }
        // visit subfolders in name order
        subdirs.reverse();
        stack.extend(subdirs);
    }
    best.map(|(p, _)| p)
}

// --------------------------------------------------------------------------- launchers

fn scan_steam() -> Vec<Candidate> {
    let mut games = Vec::new();
    let mut roots = Vec::new();
    for (hive, path) in [(Machine, "SOFTWARE\\Valve\\Steam"), (User, "Software\\Valve\\Steam")] {
        for view in VIEWS {
            let vals = reg_values(hive, path, view);
            for k in ["InstallPath", "SteamPath"] {
                if let Some(v) = vals.get(k).filter(|v| !v.is_empty()) {
                    roots.push(v.clone());
                }
            }
        }
    }
    roots.push("C:\\Program Files (x86)\\Steam".into());
    let Some(steam) = roots.into_iter().find(|r| is_file(&join(&join(r, "steamapps"), "libraryfolders.vdf"))) else {
        return games;
    };
    let mut libraries = vec![join(&steam, "steamapps")];
    if let Ok(bytes) = std::fs::read(join(&join(&steam, "steamapps"), "libraryfolders.vdf")) {
        let text = String::from_utf8_lossy(&bytes);
        let re = Regex::new(r#""path"\s+"([^"]+)""#).unwrap();
        for c in re.captures_iter(&text) {
            libraries.push(join(&c[1].replace("\\\\", "\\"), "steamapps"));
        }
    }
    let field = |text: &str, k: &str| -> Option<String> {
        Regex::new(&format!(r#"(?i)"{k}"\s+"([^"]*)""#)).ok()?.captures(text).map(|c| c[1].to_string())
    };
    let skip_name = Regex::new(r"(?i)redistributable|dedicated server|\bsdk\b|steamvr|proton").unwrap();
    let mut seen = HashSet::new();
    for lib in libraries {
        if !is_dir(&lib) || !seen.insert(paths::norm(&lib)) {
            continue;
        }
        let Ok(rd) = std::fs::read_dir(&lib) else { continue };
        let mut acfs: Vec<PathBuf> = rd
            .flatten()
            .map(|e| e.path())
            .filter(|p| {
                let n = p.file_name().map(|n| n.to_string_lossy().to_lowercase()).unwrap_or_default();
                n.starts_with("appmanifest_") && n.ends_with(".acf")
            })
            .collect();
        acfs.sort();
        for acf in acfs {
            let Ok(bytes) = std::fs::read(&acf) else { continue };
            let text = String::from_utf8_lossy(&bytes);
            let appid = field(&text, "appid");
            let name = field(&text, "name");
            let Some(installdir) = field(&text, "installdir").filter(|s| !s.is_empty()) else { continue };
            if appid.as_deref() == Some("228980") {
                continue; // Steamworks Common Redistributables
            }
            if name.as_deref().map(|n| skip_name.is_match(n)).unwrap_or(false) {
                continue;
            }
            let folder = join(&join(&lib, "common"), &installdir);
            if is_dir(&folder) {
                games.push(Candidate {
                    name: name.filter(|n| !n.is_empty()).unwrap_or(installdir),
                    folder,
                    exe: None,
                    hint: None,
                    source: "Steam",
                    steam_appid: appid.as_deref().and_then(|a| a.parse().ok()),
                });
            }
        }
    }
    games
}

/// A tidy folder path, or "" if there is none (normpath would turn "" into ".").
fn ndir(path: &str) -> String {
    if path.trim().is_empty() {
        String::new()
    } else {
        paths::normpath(path.trim())
    }
}

fn env_dir(var: &str) -> Option<PathBuf> {
    std::env::var(var).ok().filter(|v| !v.is_empty()).map(PathBuf::from)
}

/// A JSON file as a value (None if missing or not JSON).
fn read_json(path: &Path) -> Option<serde_json::Value> {
    let bytes = std::fs::read(path).ok()?;
    let text = String::from_utf8_lossy(&bytes);
    serde_json::from_str(text.trim_start_matches('\u{feff}')).ok()
}

fn scan_epic() -> Vec<Candidate> {
    let mut games = scan_epic_legacy();
    games.extend(scan_epic_new());
    games
}

/// Epic's new launcher (eglv2): installed games are in installations.jsonl, a log where the last
/// line for each installation id is its current state. Names come from the launcher's catalog
/// cache, or the folder name if that's missing.
fn scan_epic_new() -> Vec<Candidate> {
    let mut games = Vec::new();
    let Some(root) = env_dir("LOCALAPPDATA").map(|d| d.join("com.epicgames.eglv2")) else { return games };
    let Ok(text) = std::fs::read_to_string(root.join("installations.jsonl")) else { return games };

    // catalog item id -> (title, is a game?)
    let mut catalog: HashMap<String, (String, Option<bool>)> = HashMap::new();
    if let Some(items) =
        read_json(&root.join("cache").join("prod").join("catalog-cache.json")).and_then(|v| v.get("items").cloned())
    {
        if let Some(map) = items.as_object() {
            for (id, entry) in map {
                let Some(item) = entry.get("item") else { continue };
                let title = item.get("title").and_then(|t| t.as_str()).unwrap_or("").to_string();
                let is_game = item.get("categories").and_then(|c| c.as_array()).filter(|c| !c.is_empty()).map(|c| {
                    c.iter().any(|x| x.get("path").and_then(|p| p.as_str()).map(|p| p == "games").unwrap_or(false))
                });
                catalog.insert(id.clone(), (title, is_game));
            }
        }
    }

    let mut latest: HashMap<String, serde_json::Value> = HashMap::new();
    let mut order: Vec<String> = Vec::new();
    for line in text.lines() {
        let line = line.trim().trim_start_matches('\u{feff}');
        if line.is_empty() {
            continue;
        }
        let Ok(v) = serde_json::from_str::<serde_json::Value>(line) else { continue };
        let Some(id) = v.get("installationId").and_then(|i| i.as_str()).filter(|i| !i.is_empty()) else { continue };
        if !latest.contains_key(id) {
            order.push(id.to_string());
        }
        latest.insert(id.to_string(), v);
    }

    for id in order {
        let Some(v) = latest.get(&id) else { continue };
        let s = |k: &str| v.get(k).and_then(|x| x.as_str()).unwrap_or("").to_string();
        if !s("parentInstallationId").is_empty() {
            continue; // DLC / add-on installed with a game
        }
        let (dir, item) = (s("dir"), s("itemId"));
        if dir.is_empty() || item.is_empty() {
            continue;
        }
        let (title, is_game) = catalog.get(&item).cloned().unwrap_or_default();
        if is_game == Some(false) {
            continue; // Unreal Engine, tools, etc.
        }
        let folder = ndir(&dir);
        if !is_dir(&folder) {
            continue;
        }
        let name = if title.trim().is_empty() { base_name(&folder) } else { title };
        games.push(Candidate { name, folder, exe: None, hint: None, source: "Epic Games", steam_appid: None });
    }
    games
}

/// Epic's original launcher: one .item manifest per game.
fn scan_epic_legacy() -> Vec<Candidate> {
    let mut games = Vec::new();
    let program_data = std::env::var("ProgramData").unwrap_or_else(|_| "C:\\ProgramData".into());
    let manifests = PathBuf::from(program_data).join("Epic").join("EpicGamesLauncher").join("Data").join("Manifests");
    let Ok(rd) = std::fs::read_dir(&manifests) else { return games };
    for e in rd.flatten() {
        let p = e.path();
        if !p.extension().map(|x| x.eq_ignore_ascii_case("item")).unwrap_or(false) {
            continue;
        }
        let Ok(bytes) = std::fs::read(&p) else { continue };
        let Ok(m) = serde_json::from_str::<serde_json::Value>(&String::from_utf8_lossy(&bytes)) else { continue };
        let s = |k: &str| m.get(k).and_then(|v| v.as_str()).unwrap_or("").to_string();
        if m.get("bIsIncompleteInstall").and_then(|v| v.as_bool()).unwrap_or(false) {
            continue;
        }
        let cats: Vec<String> = m
            .get("AppCategories")
            .and_then(|v| v.as_array())
            .map(|a| a.iter().filter_map(|c| c.as_str()).map(|c| c.to_lowercase()).collect())
            .unwrap_or_default();
        if !cats.is_empty() && !cats.iter().any(|c| c == "games") {
            continue; // Unreal Engine, plugins, etc.
        }
        let (main, app) = (s("MainGameAppName"), s("AppName"));
        if !main.is_empty() && !app.is_empty() && main != app {
            continue; // DLC
        }
        let folder = s("InstallLocation");
        if !is_dir(&folder) {
            continue;
        }
        let launch = s("LaunchExecutable");
        let exe = if launch.is_empty() { None } else { Some(join(&folder, &launch)).filter(|p| is_file(p)) };
        let name = s("DisplayName");
        games.push(Candidate {
            name: if name.is_empty() { base_name(&folder) } else { name },
            folder,
            exe,
            hint: None,
            source: "Epic Games",
            steam_appid: None,
        });
    }
    games
}

fn scan_gog() -> Vec<Candidate> {
    let mut games = Vec::new();
    let root = "SOFTWARE\\GOG.com\\Games";
    for sub in reg_subkeys(Machine, root, KEY_WOW64_32KEY) {
        let v = reg_values(Machine, &format!("{root}\\{sub}"), KEY_WOW64_32KEY);
        if v.get("dependsOn").map(|d| !d.is_empty()).unwrap_or(false) {
            continue; // DLC
        }
        let folder = v.get("path").cloned().unwrap_or_default();
        if !is_dir(&folder) {
            continue;
        }
        let exe = v.get("exe").filter(|e| is_file(e)).cloned();
        let name = v.get("gameName").filter(|n| !n.is_empty()).cloned().unwrap_or_else(|| base_name(&folder));
        games.push(Candidate { name, folder, exe, hint: None, source: "GOG", steam_appid: None });
    }
    games
}

fn scan_ea(entries: &[HashMap<String, String>]) -> Vec<Candidate> {
    let mut games = Vec::new();
    for v in entries {
        let u = v.get("UninstallString").map(|s| s.to_lowercase()).unwrap_or_default();
        if !u.contains("eainstaller") || !u.contains("cleanup.exe") {
            continue;
        }
        let folder = v.get("InstallLocation").cloned().unwrap_or_default();
        if !is_dir(&folder) {
            continue;
        }
        let name = v.get("DisplayName").filter(|n| !n.is_empty()).cloned().unwrap_or_else(|| base_name(&folder));
        games.push(Candidate {
            name,
            folder,
            exe: None,
            hint: icon_exe(v.get("DisplayIcon")),
            source: "EA app",
            steam_appid: None,
        });
    }
    games
}

fn scan_ubisoft(entries: &[HashMap<String, String>]) -> Vec<Candidate> {
    let mut games = Vec::new();
    let re = Regex::new(r"^Uplay Install (\d+)$").unwrap();
    let mut names = HashMap::new();
    for v in entries {
        if let (Some(c), Some(n)) = (v.get("_key").and_then(|k| re.captures(k)), v.get("DisplayName")) {
            if !n.is_empty() {
                names.insert(c[1].to_string(), n.clone());
            }
        }
    }
    let root = "SOFTWARE\\Ubisoft\\Launcher\\Installs";
    for sub in reg_subkeys(Machine, root, KEY_WOW64_32KEY) {
        if sub.is_empty() || !sub.chars().all(|c| c.is_ascii_digit()) {
            continue;
        }
        let Some(dir) = reg_values(Machine, &format!("{root}\\{sub}"), KEY_WOW64_32KEY).remove("InstallDir") else {
            continue;
        };
        if dir.is_empty() {
            continue;
        }
        let folder = paths::normpath(&dir);
        if is_dir(&folder) {
            let name = names.get(&sub).cloned().unwrap_or_else(|| base_name(&folder));
            games.push(Candidate { name, folder, exe: None, hint: None, source: "Ubisoft Connect", steam_appid: None });
        }
    }
    games
}

/// Rockstar Games Launcher: its games are in "Installed apps" (uninstalled through the launcher)
/// and under Rockstar's own registry key.
fn scan_rockstar(entries: &[HashMap<String, String>]) -> Vec<Candidate> {
    let mut games = Vec::new();
    let skip = |name: &str| {
        let n = name.to_lowercase();
        n.is_empty() || n.starts_with("rockstar games") || n.contains("social club") || n == "launcher"
    };
    for v in entries {
        let publisher = v.get("Publisher").map(|s| s.to_lowercase()).unwrap_or_default();
        let u = v.get("UninstallString").map(|s| s.to_lowercase()).unwrap_or_default();
        if !publisher.contains("rockstar") || !u.contains("launcher") || !u.contains("-uninstall=") {
            continue;
        }
        let name = v.get("DisplayName").cloned().unwrap_or_default();
        if skip(&name) {
            continue;
        }
        let folder = ndir(v.get("InstallLocation").map(|s| s.trim().trim_matches('"')).unwrap_or(""));
        if !is_dir(&folder) {
            continue;
        }
        games.push(Candidate {
            name,
            folder,
            exe: None,
            hint: icon_exe(v.get("DisplayIcon")),
            source: "Rockstar Games",
            steam_appid: None,
        });
    }
    let root = "SOFTWARE\\Rockstar Games";
    for sub in reg_subkeys(Machine, root, KEY_WOW64_32KEY) {
        if skip(&sub) {
            continue;
        }
        let vals = reg_values(Machine, &format!("{root}\\{sub}"), KEY_WOW64_32KEY);
        let Some(dir) = vals.get("InstallFolder").filter(|d| !d.is_empty()) else { continue };
        let folder = ndir(dir.trim().trim_matches('"'));
        if is_dir(&folder) {
            games.push(Candidate {
                name: sub.clone(),
                folder,
                exe: None,
                hint: None,
                source: "Rockstar Games",
                steam_appid: None,
            });
        }
    }
    games
}

/// Amazon Games: each game has an "Installed apps" entry removed by Amazon Game Remover.
fn scan_amazon(entries: &[HashMap<String, String>]) -> Vec<Candidate> {
    let mut games = Vec::new();
    for v in entries {
        let u = v.get("UninstallString").map(|s| s.to_lowercase()).unwrap_or_default();
        if !u.contains("amazon game remover") {
            continue;
        }
        let folder = ndir(v.get("InstallLocation").map(|s| s.trim().trim_matches('"')).unwrap_or(""));
        if !is_dir(&folder) {
            continue;
        }
        let name = v.get("DisplayName").filter(|n| !n.is_empty()).cloned().unwrap_or_else(|| base_name(&folder));
        games.push(Candidate {
            name,
            folder,
            exe: None,
            hint: icon_exe(v.get("DisplayIcon")),
            source: "Amazon Games",
            steam_appid: None,
        });
    }
    games
}

/// Heroic Games Launcher (Epic games through Legendary, and GOG games), plus Legendary on its own.
fn scan_heroic() -> Vec<Candidate> {
    let mut games = Vec::new();
    let mut legendary_files = Vec::new();
    if let Some(appdata) = env_dir("APPDATA") {
        legendary_files.push(appdata.join("heroic").join("legendaryConfig").join("legendary").join("installed.json"));
    }
    if let Some(home) = env_dir("USERPROFILE") {
        legendary_files.push(home.join(".config").join("legendary").join("installed.json"));
    }
    for file in legendary_files {
        let Some(map) = read_json(&file).and_then(|v| v.as_object().cloned()) else { continue };
        for (_, g) in map {
            if g.get("is_dlc").and_then(|d| d.as_bool()).unwrap_or(false) {
                continue;
            }
            let platform = g.get("platform").and_then(|p| p.as_str()).unwrap_or("Windows").to_lowercase();
            if !platform.is_empty() && platform != "windows" && platform != "win32" {
                continue;
            }
            let folder = ndir(g.get("install_path").and_then(|p| p.as_str()).unwrap_or(""));
            if !is_dir(&folder) {
                continue;
            }
            let exe = g
                .get("executable")
                .and_then(|e| e.as_str())
                .filter(|e| !e.is_empty())
                .map(|e| join(&folder, e))
                .filter(|p| is_file(p));
            let name = g
                .get("title")
                .and_then(|t| t.as_str())
                .filter(|t| !t.is_empty())
                .map(str::to_string)
                .unwrap_or_else(|| base_name(&folder));
            games.push(Candidate { name, folder, exe, hint: None, source: "Heroic", steam_appid: None });
        }
    }
    if let Some(appdata) = env_dir("APPDATA") {
        let file = appdata.join("heroic").join("gog_store").join("installed.json");
        if let Some(list) = read_json(&file).and_then(|v| v.get("installed").and_then(|i| i.as_array()).cloned()) {
            for g in list {
                if g.get("is_dlc").and_then(|d| d.as_bool()).unwrap_or(false) {
                    continue;
                }
                let platform = g.get("platform").and_then(|p| p.as_str()).unwrap_or("windows").to_lowercase();
                if platform != "windows" {
                    continue;
                }
                let folder = ndir(g.get("install_path").and_then(|p| p.as_str()).unwrap_or(""));
                if !is_dir(&folder) {
                    continue;
                }
                games.push(Candidate {
                    name: base_name(&folder),
                    folder,
                    exe: None,
                    hint: None,
                    source: "Heroic",
                    steam_appid: None,
                });
            }
        }
    }
    games
}

fn scan_battlenet(entries: &[HashMap<String, String>]) -> Vec<Candidate> {
    let mut games = Vec::new();
    for v in entries {
        let u = v.get("UninstallString").map(|s| s.to_lowercase()).unwrap_or_default();
        let name = v.get("DisplayName").cloned().unwrap_or_default();
        if !u.contains("battle.net") || name.to_lowercase().starts_with("battle.net") {
            continue;
        }
        let folder = v.get("InstallLocation").cloned().unwrap_or_default();
        if !is_dir(&folder) {
            continue;
        }
        let name = if name.is_empty() { base_name(&folder) } else { name };
        games.push(Candidate {
            name,
            folder,
            exe: None,
            hint: icon_exe(v.get("DisplayIcon")),
            source: "Battle.net",
            steam_appid: None,
        });
    }
    games
}

fn xml_unescape(s: &str) -> String {
    s.replace("&quot;", "\"").replace("&apos;", "'").replace("&lt;", "<").replace("&gt;", ">").replace("&amp;", "&")
}

fn scan_xbox() -> Vec<Candidate> {
    let mut games = Vec::new();
    let visuals_re = Regex::new(r#"(?s)<ShellVisuals\b[^>]*?\bDefaultDisplayName\s*=\s*"([^"]*)""#).unwrap();
    let exe_re = Regex::new(r#"(?s)<ExecutableList\b.*?<Executable\b[^>]*?\bName\s*=\s*"([^"]*)""#).unwrap();
    for letter in b'A'..=b'Z' {
        let drive = format!("{}:\\", letter as char);
        let marker = format!("{drive}.GamingRoot");
        let Ok(data) = std::fs::read(&marker) else { continue };
        if !data.starts_with(b"RGBX") || data.len() <= 5 {
            continue;
        }
        let rel: String = data[5..].iter().filter(|&&b| b != 0).map(|&b| b as char).collect();
        let target = join(&drive, &rel);
        let Ok(rd) = std::fs::read_dir(&target) else { continue };
        let mut dirs: Vec<_> = rd.flatten().collect();
        dirs.sort_by_key(|e| e.file_name());
        for e in dirs {
            let game_dir = e.file_name().to_string_lossy().into_owned();
            let content = join(&join(&target, &game_dir), "Content");
            let config = join(&content, "MicrosoftGame.config");
            let Ok(bytes) = std::fs::read(&config) else { continue };
            let text = String::from_utf8_lossy(&bytes);
            let mut name = game_dir.clone();
            if let Some(c) = visuals_re.captures(&text) {
                let dn = xml_unescape(&c[1]);
                if !dn.is_empty() && !dn.starts_with("ms-resource") {
                    name = dn;
                }
            }
            let exe = exe_re.captures(&text).map(|c| join(&content, &xml_unescape(&c[1]))).filter(|p| is_file(p));
            games.push(Candidate { name, folder: content, exe, hint: None, source: "Xbox", steam_appid: None });
        }
    }
    games
}

/// Installed Steam games as (install folder, app id) – quick, for linking games to Steam.
pub fn steam_folders() -> Vec<(String, u32)> {
    scan_steam().into_iter().filter_map(|c| c.steam_appid.map(|id| (c.folder, id))).collect()
}

/// Run every scanner, fill in missing executables, and drop duplicates.
/// `progress` is called with each game's name as it's looked at.
pub fn scan_all(progress: &dyn Fn(&str)) -> Vec<Found> {
    let entries = uninstall_entries();
    let scanners: Vec<Box<dyn Fn() -> Vec<Candidate> + '_>> = vec![
        Box::new(scan_steam),
        Box::new(scan_epic),
        Box::new(scan_gog),
        Box::new(|| scan_ea(&entries)),
        Box::new(|| scan_ubisoft(&entries)),
        Box::new(|| scan_battlenet(&entries)),
        Box::new(scan_xbox),
        Box::new(|| scan_rockstar(&entries)),
        Box::new(|| scan_amazon(&entries)),
        Box::new(scan_heroic),
    ];
    let mut found = Vec::new();
    let mut seen = HashSet::new();
    for scanner in scanners {
        let results = std::panic::catch_unwind(std::panic::AssertUnwindSafe(|| scanner())).unwrap_or_default();
        for g in results {
            if !seen.insert(paths::norm(&g.folder)) {
                continue;
            }
            progress(&g.name);
            let exe = g.exe.clone().or_else(|| {
                std::panic::catch_unwind(|| guess_exe(&g.folder, &g.name, g.hint.as_deref())).ok().flatten()
            });
            if let Some(exe) = exe {
                found.push(Found {
                    name: g.name,
                    folder: g.folder,
                    exe,
                    source: g.source.to_string(),
                    steam_appid: g.steam_appid,
                });
            }
        }
    }
    found.sort_by_key(|g| g.name.to_lowercase());
    found
}
