//! What the setup actually does: finds older copies (this setup, the earlier Inno setup.exe, the
//! .msi, GameMonitor, or a portable copy), keeps their settings, removes them, installs the new
//! FlashMonitors.exe, makes shortcuts, sets "Launch at startup" and adds the Apps & features
//! entry. Also the uninstaller, and packing the app into the setup exe.
use crate::shell;
use std::path::{Path, PathBuf};
use std::sync::{Arc, Mutex};
use std::time::Duration;
use winreg::enums::*;
use winreg::RegKey;

pub const VERSION: &str = env!("CARGO_PKG_VERSION");
pub const APP_NAME: &str = "Flash Monitors";
pub const APP_EXE: &str = "FlashMonitors.exe";
pub const UNINSTALLER: &str = "uninstall.exe";
pub const APP_ID: &str = "FlashMonitors.App";
pub const LNK_NAME: &str = "Flash Monitors.lnk";
const DESCRIPTION: &str = "Play fullscreen games on any monitor";
const SETTINGS: &str = "settings.json";
const ICON_CACHE: &str = "icon-cache";
const CRASH_LOG: &str = "FlashMonitors-crash.log";

const UNINSTALL_KEY: &str = "Software\\Microsoft\\Windows\\CurrentVersion\\Uninstall";
/// This setup's Apps & features entry
pub const ARP_KEY: &str = "Software\\Microsoft\\Windows\\CurrentVersion\\Uninstall\\FlashMonitors";
/// The earlier Inno Setup version's entry (its AppId)
const INNO_ID: &str = "{9C3E5B7A-2F41-4D8E-B6A2-7E1F0C4D9A35}_is1";
/// Where the .msi version recorded its folder
const MSI_FOLDER_KEY: &str = "Software\\FlashMonitors\\Installer";
const RUN_KEY: &str = "Software\\Microsoft\\Windows\\CurrentVersion\\Run";
const RUN_VALUE: &str = "FlashMonitors";
const OLD_RUN_VALUE: &str = "GameMonitor";

const MAGIC: &[u8; 8] = b"FMSETUP1";

fn ms(n: u64) -> Duration {
    Duration::from_millis(n)
}

// =============================================================================== payload

/// FlashMonitors.exe (carried inside the setup) and the setup program on its own (which
/// becomes uninstall.exe).
pub struct Payload {
    pub app: Vec<u8>,
    pub stub: Vec<u8>,
}

/// Split an exe into (program, packed app) – the app sits at the end, followed by its length
/// and "FMSETUP1".
fn split(bytes: &[u8]) -> (usize, Option<std::ops::Range<usize>>) {
    let n = bytes.len();
    if n >= 16 && &bytes[n - 8..] == MAGIC {
        let mut len = [0u8; 8];
        len.copy_from_slice(&bytes[n - 16..n - 8]);
        let len = u64::from_le_bytes(len) as usize;
        if len > 0 && len <= n - 16 {
            let start = n - 16 - len;
            return (start, Some(start..n - 16));
        }
    }
    (n, None)
}

impl Payload {
    /// The app packed into this setup (None if this exe has nothing packed into it).
    pub fn load() -> Result<Option<Payload>, String> {
        let exe = std::env::current_exe().map_err(|e| e.to_string())?;
        let bytes = std::fs::read(&exe).map_err(|e| format!("couldn't read {}: {e}", exe.display()))?;
        let (stub_len, app) = split(&bytes);
        Ok(app.map(|r| Payload { app: bytes[r].to_vec(), stub: bytes[..stub_len].to_vec() }))
    }
}

/// `FlashMonitorsSetup.exe --pack FlashMonitors.exe out.exe`: this program + the app = the setup.
pub fn pack(app: &Path, out: &Path) -> Result<usize, String> {
    let exe = std::env::current_exe().map_err(|e| e.to_string())?;
    let me = std::fs::read(&exe).map_err(|e| format!("couldn't read {}: {e}", exe.display()))?;
    let (stub_len, _) = split(&me);
    let app_bytes = std::fs::read(app).map_err(|e| format!("couldn't read {}: {e}", app.display()))?;
    if app_bytes.len() < 1024 || &app_bytes[..2] != b"MZ" {
        return Err(format!("{} isn't a program", app.display()));
    }
    let mut data = Vec::with_capacity(stub_len + app_bytes.len() + 16);
    data.extend_from_slice(&me[..stub_len]);
    data.extend_from_slice(&app_bytes);
    data.extend_from_slice(&(app_bytes.len() as u64).to_le_bytes());
    data.extend_from_slice(MAGIC);
    if let Some(parent) = out.parent() {
        let _ = std::fs::create_dir_all(parent);
    }
    std::fs::write(out, &data).map_err(|e| format!("couldn't write {}: {e}", out.display()))?;
    Ok(data.len())
}

// =============================================================================== finding older copies

#[derive(Clone, Copy, Debug, PartialEq)]
pub enum Root {
    User,
    Machine64,
    Machine32,
}

impl Root {
    fn open(self, path: &str) -> Option<RegKey> {
        let (hive, view) = match self {
            Root::User => (HKEY_CURRENT_USER, 0),
            Root::Machine64 => (HKEY_LOCAL_MACHINE, KEY_WOW64_64KEY),
            Root::Machine32 => (HKEY_LOCAL_MACHINE, KEY_WOW64_32KEY),
        };
        RegKey::predef(hive).open_subkey_with_flags(path, KEY_READ | view).ok()
    }
}

const ROOTS: [Root; 3] = [Root::User, Root::Machine64, Root::Machine32];

#[derive(Clone, Debug)]
pub struct InnoInstall {
    pub root: Root,
    pub version: String,
    pub location: Option<PathBuf>,
    pub uninstaller: Option<PathBuf>,
}

#[derive(Clone, Debug)]
pub struct MsiInstall {
    pub root: Root,
    pub code: String,
    pub version: String,
}

/// Everything setup found about earlier copies.
#[derive(Clone, Debug, Default)]
pub struct Found {
    /// installed by this setup before: (version, folder)
    pub ours: Option<(String, Option<PathBuf>)>,
    pub inno: Vec<InnoInstall>,
    pub msi: Vec<MsiInstall>,
    pub msi_folder: Option<PathBuf>,
    /// folder of the exe "Launch at startup" points at
    pub run_flash: Option<PathBuf>,
    /// folder of the earlier GameMonitor (from its startup entry)
    pub run_game_monitor: Option<PathBuf>,
}

fn text(key: &RegKey, name: &str) -> Option<String> {
    key.get_value::<String, _>(name).ok().map(|s| s.trim().to_string()).filter(|s| !s.is_empty())
}

fn folder(s: Option<String>) -> Option<PathBuf> {
    s.map(|s| PathBuf::from(s.trim().trim_matches('"').trim_end_matches(['\\', '/'])))
        .filter(|p| !p.as_os_str().is_empty())
}

/// `"C:\path\Program.exe" --startup` -> C:\path\Program.exe
fn exe_of_command(cmd: &str) -> PathBuf {
    let c = cmd.trim();
    let exe = if let Some(rest) = c.strip_prefix('"') {
        rest.split('"').next().unwrap_or("")
    } else {
        c.split(' ').next().unwrap_or("")
    };
    PathBuf::from(exe)
}

/// Same folder? (case-insensitive, ignores a trailing backslash)
pub fn same_dir(a: &Path, b: &Path) -> bool {
    let n = |p: &Path| p.to_string_lossy().trim_end_matches(['\\', '/']).replace('/', "\\").to_lowercase();
    n(a) == n(b)
}

fn appdata_dir() -> Option<PathBuf> {
    std::env::var("APPDATA").ok().map(|a| PathBuf::from(a).join("FlashMonitors"))
}

pub fn default_dir() -> PathBuf {
    let base = std::env::var("LOCALAPPDATA").map(PathBuf::from).unwrap_or_else(|_| {
        PathBuf::from(std::env::var("USERPROFILE").unwrap_or_else(|_| "C:\\Users\\Public".into()))
            .join("AppData")
            .join("Local")
    });
    base.join("Programs").join(APP_NAME)
}

impl Found {
    pub fn detect() -> Found {
        let mut f = Found::default();

        if let Some(k) = Root::User.open(ARP_KEY) {
            let version = text(&k, "DisplayVersion").unwrap_or_default();
            f.ours = Some((version, folder(text(&k, "InstallLocation"))));
        }

        let inno_path = format!("{UNINSTALL_KEY}\\{INNO_ID}");
        for root in ROOTS {
            let Some(k) = root.open(&inno_path) else { continue };
            let location = folder(text(&k, "InstallLocation"));
            if f.inno.iter().any(|i| match (&i.location, &location) {
                (Some(a), Some(b)) => same_dir(a, b),
                _ => false,
            }) {
                continue; // the same install seen through two registry views
            }
            let uninstaller = text(&k, "UninstallString").map(|s| exe_of_command(&s));
            f.inno.push(InnoInstall {
                root,
                version: text(&k, "DisplayVersion").unwrap_or_default(),
                location,
                uninstaller,
            });
        }

        for root in ROOTS {
            let Some(list) = root.open(UNINSTALL_KEY) else { continue };
            for name in list.enum_keys().flatten() {
                let Some(k) = root.open(&format!("{UNINSTALL_KEY}\\{name}")) else { continue };
                let is_ours = text(&k, "DisplayName").as_deref() == Some(APP_NAME);
                let is_msi = k.get_value::<u32, _>("WindowsInstaller").map(|v| v == 1).unwrap_or(false);
                if is_ours && is_msi && name.starts_with('{') && !f.msi.iter().any(|m| m.code == name) {
                    f.msi.push(MsiInstall {
                        root,
                        code: name,
                        version: text(&k, "DisplayVersion").unwrap_or_default(),
                    });
                }
            }
        }

        if let Some(k) = Root::User.open(MSI_FOLDER_KEY) {
            f.msi_folder = folder(text(&k, "Program"));
        }

        if let Some(k) = Root::User.open(RUN_KEY) {
            f.run_flash = text(&k, RUN_VALUE).and_then(|c| exe_of_command(&c).parent().map(Path::to_path_buf));
            f.run_game_monitor =
                text(&k, OLD_RUN_VALUE).and_then(|c| exe_of_command(&c).parent().map(Path::to_path_buf));
        }
        f
    }

    /// The version that's installed now, if any.
    pub fn previous_version(&self) -> Option<String> {
        let v = self
            .ours
            .as_ref()
            .map(|o| o.0.clone())
            .or_else(|| self.inno.first().map(|i| i.version.clone()))
            .or_else(|| self.msi.first().map(|m| m.version.clone()))?;
        // the .msi shows four-part versions (2.0.0.0)
        let v = v.strip_suffix(".0").filter(|s| s.matches('.').count() >= 2).map(str::to_string).unwrap_or(v);
        Some(if v.is_empty() { "An older version".into() } else { v })
    }

    /// The folder the installed version lives in (this setup's or the Inno setup's).
    pub fn previous_location(&self) -> Option<PathBuf> {
        self.ours.as_ref().and_then(|o| o.1.clone()).or_else(|| self.inno.iter().find_map(|i| i.location.clone()))
    }

    pub fn anything(&self) -> bool {
        self.ours.is_some()
            || !self.inno.is_empty()
            || !self.msi.is_empty()
            || self.run_flash.is_some()
            || self.run_game_monitor.is_some()
    }

    /// Folders that may hold settings.json, best first.
    pub fn settings_sources(&self) -> Vec<PathBuf> {
        let mut v: Vec<PathBuf> = Vec::new();
        let mut add = |p: Option<PathBuf>| {
            if let Some(p) = p {
                if !v.iter().any(|q| same_dir(q, &p)) {
                    v.push(p);
                }
            }
        };
        add(self.ours.as_ref().and_then(|o| o.1.clone()));
        for i in &self.inno {
            add(i.location.clone());
        }
        add(self.msi_folder.clone());
        add(self.run_flash.clone());
        add(self.run_game_monitor.clone());
        add(appdata_dir());
        v
    }

    /// The folder whose settings the new install will use: the install folder itself if it
    /// already has settings, otherwise the best older copy.
    pub fn settings_folder(&self, dir: &Path) -> Option<PathBuf> {
        if dir.join(SETTINGS).is_file() {
            return Some(dir.to_path_buf());
        }
        self.settings_sources().into_iter().find(|p| p.join(SETTINGS).is_file())
    }

    /// Was "Launch at startup" on in the settings that will be kept?
    pub fn startup_setting(&self, dir: &Path) -> Option<bool> {
        let folder = self.settings_folder(dir)?;
        let text = std::fs::read_to_string(folder.join(SETTINGS)).ok()?;
        let v: serde_json::Value = serde_json::from_str(text.trim_start_matches('\u{feff}')).ok()?;
        Some(match v.get("startup") {
            Some(serde_json::Value::Bool(b)) => *b,
            Some(serde_json::Value::Number(n)) => n.as_f64().unwrap_or(0.0) != 0.0,
            Some(serde_json::Value::String(s)) => !s.is_empty() && s != "0",
            _ => false,
        })
    }

    /// The blue notice on the welcome page.
    pub fn notice(&self) -> Option<String> {
        if let Some(v) = self.previous_version() {
            return Some(if v == VERSION {
                format!(
                    "{APP_NAME} {v} is already installed. Setup will close it and install {VERSION} again. Your settings are kept."
                )
            } else {
                format!(
                    "{APP_NAME} {v} is already installed. Setup will close it, remove it and update to {VERSION}. Your settings are kept."
                )
            });
        }
        if self.run_game_monitor.is_some() {
            return Some(
                "GameMonitor is set up on this PC. Setup will close it and bring your games and settings over to Flash Monitors."
                    .into(),
            );
        }
        if let Some(dir) = &self.run_flash {
            return Some(format!(
                "{APP_NAME} is running from {}. Setup will close it and bring your games and settings over to the installed copy.",
                dir.display()
            ));
        }
        None
    }
}

pub fn desktop_shortcut_exists() -> bool {
    shell::desktop_dir().map(|d| d.join(LNK_NAME).exists()).unwrap_or(false)
}

/// Is this a folder setup can install to? Doesn't create anything.
pub fn check_dir(input: &str) -> Result<PathBuf, String> {
    let s = input.trim().trim_matches('"').trim_end_matches(['\\', '/']);
    if s.is_empty() {
        return Err("Choose a folder to install to.".into());
    }
    let dir = PathBuf::from(s);
    if !dir.is_absolute() || s.len() < 3 {
        return Err("Use a full folder path, like C:\\Users\\you\\Apps\\Flash Monitors.".into());
    }
    if dir.is_file() {
        return Err("That's a file, not a folder.".into());
    }
    // the nearest folder that exists must be writable
    let mut probe_dir = dir.clone();
    while !probe_dir.is_dir() {
        match probe_dir.parent() {
            Some(p) => probe_dir = p.to_path_buf(),
            None => return Err("That drive isn't available.".into()),
        }
    }
    let probe = probe_dir.join(format!(".flashmonitors-setup-{}", std::process::id()));
    match std::fs::write(&probe, b"") {
        Ok(()) => {
            let _ = std::fs::remove_file(&probe);
            Ok(dir)
        }
        Err(_) => Err(
            "Setup can't write to this folder without admin rights. Pick one in your user folder (the default is a good choice)."
                .into(),
        ),
    }
}

// =============================================================================== progress

#[derive(Clone, Copy, PartialEq, Debug)]
pub enum StepState {
    Waiting,
    Working,
    Done,
    Skipped,
    Failed,
}

#[derive(Debug)]
pub struct Progress {
    pub steps: Vec<(String, StepState)>,
    pub finished: bool,
    pub error: Option<String>,
    pub warnings: Vec<String>,
    /// where the kept settings came from (None = fresh, or already in the install folder)
    pub kept_settings_from: Option<PathBuf>,
}

impl Progress {
    pub fn new(labels: &[&str]) -> Progress {
        Progress {
            steps: labels.iter().map(|l| (l.to_string(), StepState::Waiting)).collect(),
            finished: false,
            error: None,
            warnings: Vec::new(),
            kept_settings_from: None,
        }
    }

    pub fn fraction(&self) -> f32 {
        if self.finished {
            return 1.0;
        }
        let n = self.steps.len().max(1) as f32;
        let done = self
            .steps
            .iter()
            .map(|(_, s)| match s {
                StepState::Done | StepState::Skipped | StepState::Failed => 1.0,
                StepState::Working => 0.5,
                StepState::Waiting => 0.0,
            })
            .sum::<f32>();
        done / n
    }
}

/// Updates the shared progress (and redraws the window, if there is one).
#[derive(Clone)]
pub struct Reporter {
    pub progress: Arc<Mutex<Progress>>,
    pub ctx: Option<egui::Context>,
    /// a short pause between steps so you can see them tick off (none in silent mode)
    pub pace: bool,
}

impl Reporter {
    fn with(&self, f: impl FnOnce(&mut Progress)) {
        if let Ok(mut p) = self.progress.lock() {
            f(&mut p);
        }
        if let Some(ctx) = &self.ctx {
            ctx.request_repaint();
        }
    }

    fn set(&self, i: usize, s: StepState) {
        self.with(|p| {
            if let Some(step) = p.steps.get_mut(i) {
                step.1 = s;
            }
        });
        if self.pace && s != StepState::Working {
            std::thread::sleep(ms(180));
        }
    }

    fn warn(&self, w: String) {
        self.with(|p| p.warnings.push(w));
    }

    fn finish(&self, error: Option<String>) {
        self.with(|p| {
            p.finished = true;
            p.error = error;
        });
    }
}

// =============================================================================== install

pub const INSTALL_STEPS: [&str; 6] = [
    "Closing Flash Monitors",
    "Keeping your settings",
    "Removing the older version",
    "Copying files",
    "Creating shortcuts",
    "Finishing up",
];

pub struct Plan {
    pub dir: PathBuf,
    pub start_menu: bool,
    pub desktop: bool,
    pub startup: bool,
    pub found: Found,
    pub payload: Arc<Payload>,
}

/// Close Flash Monitors (tray part and window) and the earlier GameMonitor.
fn close_running() {
    let a = shell::run_hidden("taskkill.exe", &["/F", "/IM", APP_EXE]);
    let b = shell::run_hidden("taskkill.exe", &["/F", "/IM", "GameMonitor.exe"]);
    if a == Some(0) || b == Some(0) {
        std::thread::sleep(ms(800)); // let Windows let go of the files
    }
}

fn copy_folder_files(src: &Path, dest: &Path) {
    let Ok(rd) = std::fs::read_dir(src) else { return };
    let _ = std::fs::create_dir_all(dest);
    for e in rd.flatten() {
        if e.path().is_file() {
            let target = dest.join(e.file_name());
            if !target.exists() {
                let _ = std::fs::copy(e.path(), target);
            }
        }
    }
}

/// Copy settings.json and the icon cache into the install folder from the best older copy.
/// Returns where they came from (None if the folder already had settings, or there were none).
fn keep_settings(plan: &Plan) -> Result<Option<PathBuf>, String> {
    let Some(from) = plan.found.settings_folder(&plan.dir) else { return Ok(None) };
    if same_dir(&from, &plan.dir) {
        return Ok(None); // already there (updating in place)
    }
    std::fs::create_dir_all(&plan.dir).map_err(|e| format!("couldn't create {}: {e}", plan.dir.display()))?;
    std::fs::copy(from.join(SETTINGS), plan.dir.join(SETTINGS))
        .map_err(|e| format!("couldn't copy your settings from {}: {e}", from.display()))?;
    copy_folder_files(&from.join(ICON_CACHE), &plan.dir.join(ICON_CACHE));
    Ok(Some(from))
}

/// Wait (up to `secs`) until a registry key is gone.
fn wait_for_key_gone(root: Root, path: &str, secs: u64) -> bool {
    for _ in 0..secs * 4 {
        if root.open(path).is_none() {
            return true;
        }
        std::thread::sleep(ms(250));
    }
    root.open(path).is_none()
}

fn remove_files(dir: &Path, with_settings: bool) {
    for f in [APP_EXE, UNINSTALLER] {
        let _ = remove_with_retry(&dir.join(f));
    }
    if with_settings {
        for f in [SETTINGS, "settings.json.tmp", "settings.backup.json", "settings.backup.json.tmp", "settings.damaged.json", CRASH_LOG] {
            let _ = std::fs::remove_file(dir.join(f));
        }
        let _ = std::fs::remove_dir_all(dir.join(ICON_CACHE));
    }
    let _ = std::fs::remove_dir(dir); // only if it's now empty
}

fn remove_with_retry(path: &Path) -> std::io::Result<()> {
    let mut last = Ok(());
    for _ in 0..15 {
        match std::fs::remove_file(path) {
            Ok(()) => return Ok(()),
            Err(e) if e.kind() == std::io::ErrorKind::NotFound => return Ok(()),
            Err(e) => {
                last = Err(e);
                std::thread::sleep(ms(300));
            }
        }
    }
    last
}

/// Remove the older installs. Returns true if there was something to remove.
fn remove_old(plan: &Plan, rep: &Reporter) -> bool {
    let mut removed = false;

    // the earlier Inno Setup version: run its uninstaller quietly
    let inno_path = format!("{UNINSTALL_KEY}\\{INNO_ID}");
    for inno in &plan.found.inno {
        removed = true;
        match &inno.uninstaller {
            Some(unins) if unins.is_file() => {
                let u = unins.to_string_lossy().to_string();
                shell::run_hidden(&u, &["/VERYSILENT", "/SUPPRESSMSGBOXES", "/NORESTART"]);
                // Inno's uninstaller carries on from a copy of itself, so wait for it to finish
                if !wait_for_key_gone(inno.root, &inno_path, 30) {
                    rep.warn(format!("The older version {} may not have been fully removed.", inno.version));
                }
            }
            _ => {
                // its uninstaller is missing: tidy up by hand
                if let Some(loc) = &inno.location {
                    if !same_dir(loc, &plan.dir) {
                        remove_files(loc, true);
                    }
                }
                if inno.root == Root::User {
                    let _ = RegKey::predef(HKEY_CURRENT_USER).delete_subkey_all(&inno_path);
                }
            }
        }
    }

    // the .msi version
    for m in &plan.found.msi {
        removed = true;
        let code = m.code.as_str();
        let ok = if m.root == Root::User {
            shell::run_hidden("msiexec.exe", &["/x", code, "/qn", "/norestart"])
        } else {
            // installed for all users: Windows asks for permission
            shell::run_visible("msiexec.exe", &["/x", code, "/passive", "/norestart"])
        };
        if !matches!(ok, Some(0) | Some(1605) | Some(3010)) {
            let why = ok.map(|c| format!("error {c}")).unwrap_or_else(|| "msiexec didn't start".into());
            rep.warn(format!(
                "The older .msi version couldn't be removed automatically ({why}). You can remove it from Settings > Apps."
            ));
        }
    }
    if !plan.found.msi.is_empty() {
        let _ = RegKey::predef(HKEY_CURRENT_USER).delete_subkey_all(MSI_FOLDER_KEY);
    }

    // an earlier copy of this setup in a different folder
    if let Some((_, Some(old))) = &plan.found.ours {
        if !same_dir(old, &plan.dir) {
            removed = true;
            let kept = plan.dir.join(SETTINGS).is_file();
            remove_files(old, kept);
        }
    }

    // GameMonitor's startup entry would start a second copy
    if plan.found.run_game_monitor.is_some() {
        removed = true;
        if let Ok(k) = RegKey::predef(HKEY_CURRENT_USER).open_subkey_with_flags(RUN_KEY, KEY_ALL_ACCESS) {
            let _ = k.delete_value(OLD_RUN_VALUE);
        }
    }
    removed
}

fn write_with_retry(path: &Path, bytes: &[u8]) -> Result<(), String> {
    let mut last = String::new();
    for _ in 0..20 {
        match std::fs::write(path, bytes) {
            Ok(()) => return Ok(()),
            Err(e) => {
                last = e.to_string();
                std::thread::sleep(ms(300));
            }
        }
    }
    Err(format!("couldn't write {} ({last}). Close Flash Monitors and try again.", path.display()))
}

fn write_files(plan: &Plan) -> Result<(), String> {
    std::fs::create_dir_all(&plan.dir).map_err(|e| format!("couldn't create {}: {e}", plan.dir.display()))?;
    write_with_retry(&plan.dir.join(APP_EXE), &plan.payload.app)?;
    write_with_retry(&plan.dir.join(UNINSTALLER), &plan.payload.stub)?;
    Ok(())
}

fn shortcuts(plan: &Plan, rep: &Reporter) -> bool {
    let exe = plan.dir.join(APP_EXE);
    let mut made = false;
    for (want, place) in [(plan.start_menu, shell::programs_dir()), (plan.desktop, shell::desktop_dir())] {
        let Some(place) = place else { continue };
        let lnk = place.join(LNK_NAME);
        if want {
            match shell::create_shortcut(&lnk, &exe, &plan.dir, DESCRIPTION, APP_ID) {
                Ok(()) => made = true,
                Err(e) => rep.warn(format!("Couldn't create the shortcut {}: {e}", lnk.display())),
            }
        } else {
            let _ = std::fs::remove_file(&lnk);
        }
    }
    made
}

/// Turn the "startup" switch in settings.json on or off to match the Run entry.
fn set_startup_setting(dir: &Path, on: bool) {
    let path = dir.join(SETTINGS);
    match std::fs::read_to_string(&path) {
        Ok(text) => {
            let Ok(mut v) = serde_json::from_str::<serde_json::Value>(text.trim_start_matches('\u{feff}')) else {
                return;
            };
            let Some(obj) = v.as_object_mut() else { return };
            if obj.get("startup").and_then(|s| s.as_bool()) == Some(on) {
                return;
            }
            obj.insert("startup".into(), serde_json::Value::Bool(on));
            if let Ok(out) = serde_json::to_string_pretty(&v) {
                let tmp = dir.join("settings.json.tmp");
                if std::fs::write(&tmp, out.as_bytes()).is_ok() && std::fs::rename(&tmp, &path).is_err() {
                    let _ = std::fs::write(&path, out.as_bytes());
                }
            }
        }
        Err(e) if on && e.kind() == std::io::ErrorKind::NotFound => {
            let _ = std::fs::write(&path, b"{\n  \"startup\": true\n}");
        }
        Err(_) => {}
    }
}

fn finish_up(plan: &Plan) -> Result<(), String> {
    let hkcu = RegKey::predef(HKEY_CURRENT_USER);
    let exe = plan.dir.join(APP_EXE);

    // Launch at startup
    if let Ok((run, _)) = hkcu.create_subkey(RUN_KEY) {
        let _ = run.delete_value(OLD_RUN_VALUE);
        if plan.startup {
            let _ = run.set_value(RUN_VALUE, &format!("\"{}\" --startup", exe.display()));
        } else {
            let _ = run.delete_value(RUN_VALUE);
        }
    }
    set_startup_setting(&plan.dir, plan.startup);

    // Apps & features
    let (k, _) = hkcu.create_subkey(ARP_KEY).map_err(|e| format!("couldn't add Flash Monitors to Apps: {e}"))?;
    let uninst = plan.dir.join(UNINSTALLER);
    let size_kb = ((plan.payload.app.len() + plan.payload.stub.len()) / 1024) as u32;
    let _ = k.set_value("DisplayName", &APP_NAME.to_string());
    let _ = k.set_value("DisplayVersion", &VERSION.to_string());
    let _ = k.set_value("Publisher", &"Flash".to_string());
    let _ = k.set_value("DisplayIcon", &format!("\"{}\",0", exe.display()));
    let _ = k.set_value("InstallLocation", &plan.dir.display().to_string());
    let _ = k.set_value("UninstallString", &format!("\"{}\" --uninstall", uninst.display()));
    let _ = k.set_value("QuietUninstallString", &format!("\"{}\" --uninstall --silent", uninst.display()));
    let _ = k.set_value("NoModify", &1u32);
    let _ = k.set_value("NoRepair", &1u32);
    let _ = k.set_value("EstimatedSize", &size_kb);
    if let Some(date) = today_yyyymmdd() {
        let _ = k.set_value("InstallDate", &date);
    }
    Ok(())
}

/// Today's date as YYYYMMDD (UTC is close enough for Apps & features).
fn today_yyyymmdd() -> Option<String> {
    let secs = std::time::SystemTime::now().duration_since(std::time::UNIX_EPOCH).ok()?.as_secs() as i64;
    let days = secs.div_euclid(86_400);
    // civil-from-days (Howard Hinnant)
    let z = days + 719_468;
    let era = z.div_euclid(146_097);
    let doe = z - era * 146_097;
    let yoe = (doe - doe / 1460 + doe / 36_524 - doe / 146_096) / 365;
    let doy = doe - (365 * yoe + yoe / 4 - yoe / 100);
    let mp = (5 * doy + 2) / 153;
    let d = doy - (153 * mp + 2) / 5 + 1;
    let m = if mp < 10 { mp + 3 } else { mp - 9 };
    let y = yoe + era * 400 + if m <= 2 { 1 } else { 0 };
    Some(format!("{y:04}{m:02}{d:02}"))
}

pub fn run_install(plan: Plan, rep: Reporter) {
    use StepState::*;
    let result = (|| -> Result<(), String> {
        rep.set(0, Working);
        close_running();
        rep.set(0, Done);

        rep.set(1, Working);
        match keep_settings(&plan) {
            Ok(Some(from)) => {
                rep.with(|p| p.kept_settings_from = Some(from));
                rep.set(1, Done);
            }
            Ok(None) => rep.set(1, if plan.found.settings_folder(&plan.dir).is_some() { Done } else { Skipped }),
            Err(e) => {
                rep.warn(format!("Your settings couldn't be copied: {e}"));
                rep.set(1, Failed);
            }
        }

        rep.set(2, Working);
        let removed = remove_old(&plan, &rep);
        rep.set(2, if removed { Done } else { Skipped });

        rep.set(3, Working);
        if let Err(e) = write_files(&plan) {
            rep.set(3, Failed);
            return Err(e);
        }
        rep.set(3, Done);

        rep.set(4, Working);
        let made = shortcuts(&plan, &rep);
        rep.set(4, if made { Done } else { Skipped });

        rep.set(5, Working);
        if let Err(e) = finish_up(&plan) {
            rep.set(5, Failed);
            return Err(e);
        }
        rep.set(5, Done);
        Ok(())
    })();
    rep.finish(result.err());
}

// =============================================================================== uninstall

pub const UNINSTALL_STEPS: [&str; 4] =
    ["Closing Flash Monitors", "Removing shortcuts", "Removing files", "Cleaning up"];

pub fn run_uninstall(dir: PathBuf, remove_settings: bool, rep: Reporter) {
    use StepState::*;
    rep.set(0, Working);
    close_running();
    rep.set(0, Done);

    rep.set(1, Working);
    for place in [shell::programs_dir(), shell::desktop_dir()].into_iter().flatten() {
        let _ = std::fs::remove_file(place.join(LNK_NAME));
    }
    rep.set(1, Done);

    rep.set(2, Working);
    remove_files(&dir, remove_settings);
    if remove_settings {
        if let Some(a) = appdata_dir() {
            let _ = std::fs::remove_dir_all(a);
        }
    }
    if dir.join(APP_EXE).exists() {
        rep.warn(format!("Some files couldn't be removed from {}. You can delete the folder yourself.", dir.display()));
        rep.set(2, Failed);
    } else {
        rep.set(2, Done);
    }

    rep.set(3, Working);
    let hkcu = RegKey::predef(HKEY_CURRENT_USER);
    if let Ok(run) = hkcu.open_subkey_with_flags(RUN_KEY, KEY_ALL_ACCESS) {
        // only our entry (another copy of Flash Monitors elsewhere keeps its own)
        let ours = run
            .get_value::<String, _>(RUN_VALUE)
            .ok()
            .map(|c| exe_of_command(&c).parent().map(|p| same_dir(p, &dir)).unwrap_or(false))
            .unwrap_or(false);
        if ours {
            let _ = run.delete_value(RUN_VALUE);
        }
    }
    let _ = hkcu.delete_subkey_all(ARP_KEY);
    let _ = std::fs::remove_file(std::env::temp_dir().join("FlashMonitors-status.json"));
    rep.set(3, Done);
    rep.finish(None);
}
