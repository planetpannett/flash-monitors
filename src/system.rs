//! Single-instance mutexes, "Launch at startup", and finding/opening the settings window.
use crate::log::trace;
use crate::win::*;
use std::os::windows::process::CommandExt;
use winreg::enums::*;
use winreg::RegKey;

pub const CORE_MUTEX: &str = "Local\\FlashMonitors.Core";
pub const UI_MUTEX: &str = "Local\\FlashMonitors.Settings";
pub const WINDOW_TITLE: &str = "Flash Monitors";
const RUN_KEY: &str = "Software\\Microsoft\\Windows\\CurrentVersion\\Run";
const RUN_VALUE: &str = "FlashMonitors";
/// The startup entry the earlier GameMonitor used; replaced by ours.
const OLD_RUN_VALUE: &str = "GameMonitor";

/// Single-instance check with a named mutex (held for the life of the process).
/// Returns true if another copy already holds it.
pub fn already_running(name: &str) -> bool {
    let w = wide(name);
    unsafe {
        let _handle = CreateMutexW(std::ptr::null(), 0, w.as_ptr()); // deliberately never closed
        GetLastError() == ERROR_ALREADY_EXISTS
    }
}

/// Where settings.json, icon-cache and the log go: next to the exe if that folder can be
/// written to (a normal or installed copy), otherwise %APPDATA%\FlashMonitors.
pub fn data_dir() -> std::path::PathBuf {
    let exe_dir = std::env::current_exe().ok().and_then(|e| e.parent().map(|p| p.to_path_buf()));
    if let Some(dir) = exe_dir {
        let probe = dir.join(".flashmonitors-write-test");
        if std::fs::write(&probe, b"").is_ok() {
            let _ = std::fs::remove_file(&probe);
            return dir;
        }
    }
    let dir = std::path::PathBuf::from(std::env::var("APPDATA").unwrap_or_default()).join("FlashMonitors");
    let _ = std::fs::create_dir_all(&dir);
    dir
}

/// On the first run of a new copy (e.g. just installed), copy settings.json and the icon cache
/// from the copy that "Launch at startup" pointed at before (Flash Monitors or GameMonitor), so
/// your games and choices carry over. Does nothing once settings.json exists.
pub fn import_old_settings() {
    if std::path::Path::new(crate::settings::FILE).exists() {
        return;
    }
    let Ok(run) = RegKey::predef(HKEY_CURRENT_USER).open_subkey_with_flags(RUN_KEY, KEY_READ) else { return };
    let here = std::env::current_dir().unwrap_or_default();
    for value in [RUN_VALUE, OLD_RUN_VALUE] {
        let Ok(cmd) = run.get_value::<String, _>(value) else { continue };
        // "C:\path\FlashMonitors.exe" --startup  ->  C:\path
        let exe = cmd.trim().trim_start_matches('"').split('"').next().unwrap_or("").to_string();
        let Some(old_dir) = std::path::Path::new(&exe).parent().map(|p| p.to_path_buf()) else { continue };
        if old_dir == here {
            continue;
        }
        let old_settings = old_dir.join(crate::settings::FILE);
        if std::fs::copy(&old_settings, crate::settings::FILE).is_ok() {
            if let Ok(rd) = std::fs::read_dir(old_dir.join("icon-cache")) {
                let _ = std::fs::create_dir_all("icon-cache");
                for e in rd.flatten() {
                    let _ = std::fs::copy(e.path(), std::path::Path::new("icon-cache").join(e.file_name()));
                }
            }
            return;
        }
    }
}

/// Is the background part (tray) running right now?
pub fn core_running() -> bool {
    let w = wide(CORE_MUTEX);
    unsafe {
        let h = OpenMutexW(SYNCHRONIZE, 0, w.as_ptr());
        if h != 0 {
            CloseHandle(h);
            true
        } else {
            false
        }
    }
}

pub fn exe_path() -> String {
    std::env::current_exe().map(|p| p.to_string_lossy().into_owned()).unwrap_or_default()
}

/// The command Windows runs at sign-in: always a windowless, tray-only launch.
pub fn startup_command() -> String {
    format!("\"{}\" --startup", exe_path())
}

pub fn set_startup_entry(enabled: bool) {
    let hkcu = RegKey::predef(HKEY_CURRENT_USER);
    match hkcu.create_subkey(RUN_KEY) {
        Ok((key, _)) => {
            // the earlier GameMonitor's entry would start a second copy
            let _ = key.delete_value(OLD_RUN_VALUE);
            if enabled {
                if let Err(e) = key.set_value(RUN_VALUE, &startup_command()) {
                    trace(&format!("couldn't set the startup entry: {e}"));
                }
            } else {
                let _ = key.delete_value(RUN_VALUE);
            }
        }
        Err(e) => trace(&format!("couldn't open the Run key: {e}")),
    }
}

/// If "Launch at startup" is on, make sure the registry points at this exe (fixes entries
/// saved by the earlier GameMonitor, or after moving the exe).
pub fn sync_startup_entry(enabled: bool) {
    if !enabled {
        return;
    }
    let key = RegKey::predef(HKEY_CURRENT_USER).open_subkey_with_flags(RUN_KEY, KEY_READ).ok();
    let current: Option<String> = key.as_ref().and_then(|k| k.get_value(RUN_VALUE).ok());
    let old: Option<String> = key.as_ref().and_then(|k| k.get_value(OLD_RUN_VALUE).ok());
    if current.as_deref() != Some(startup_command().as_str()) || old.is_some() {
        set_startup_entry(true);
    }
}

struct Search {
    exe_name: String,
    own: bool,
    found: Vec<H>,
}

unsafe extern "system" fn enum_cb(hwnd: H, lparam: isize) -> BOOL {
    let search = &mut *(lparam as *mut Search);
    let mut buf = [0u16; 64];
    let n = GetWindowTextW(hwnd, buf.as_mut_ptr(), buf.len() as i32);
    if n <= 0 || String::from_utf16_lossy(&buf[..n as usize]) != WINDOW_TITLE {
        return 1;
    }
    let mut pid = 0u32;
    GetWindowThreadProcessId(hwnd, &mut pid);
    if search.own {
        if pid == GetCurrentProcessId() {
            search.found.push(hwnd);
        }
        return 1;
    }
    if pid == GetCurrentProcessId() {
        return 1;
    }
    let same_exe = crate::procs::image_path(pid)
        .map(|p| crate::paths::file_name(&p).eq_ignore_ascii_case(&search.exe_name))
        .unwrap_or(false);
    if same_exe && IsWindowVisible(hwnd) != 0 {
        search.found.push(hwnd);
        return 0;
    }
    1
}

fn find_windows(own: bool) -> Vec<H> {
    let mut search = Search { exe_name: crate::paths::file_name(&exe_path()), own, found: Vec::new() };
    unsafe {
        EnumWindows(enum_cb, &mut search as *mut Search as isize);
    }
    search.found
}

/// Bring an already-open settings window to the front. Returns true if one was found.
pub fn focus_settings_window() -> bool {
    let found = find_windows(false);
    unsafe {
        for &hwnd in &found {
            if IsIconic(hwnd) != 0 {
                ShowWindow(hwnd, SW_RESTORE);
            } else {
                ShowWindow(hwnd, SW_SHOW);
            }
            SetForegroundWindow(hwnd);
        }
    }
    !found.is_empty()
}

/// Give our own (borderless) window Windows 11's rounded corners. Returns true once done.
pub fn round_own_window() -> bool {
    let found = find_windows(true);
    for &hwnd in &found {
        let pref: u32 = DWMWCP_ROUND;
        unsafe {
            DwmSetWindowAttribute(
                hwnd,
                DWMWA_WINDOW_CORNER_PREFERENCE,
                &pref as *const u32 as *const std::ffi::c_void,
                std::mem::size_of::<u32>() as u32,
            );
        }
    }
    !found.is_empty()
}

/// Open the settings window (or bring it to the front if it's already open).
pub fn open_settings() -> Option<std::process::Child> {
    unsafe {
        AllowSetForegroundWindow(ASFW_ANY);
    }
    if focus_settings_window() {
        return None;
    }
    trace("opening settings window");
    let cwd = std::env::current_dir().unwrap_or_default();
    match std::process::Command::new(exe_path()).arg("--ui").current_dir(cwd).creation_flags(0).spawn() {
        Ok(c) => Some(c),
        Err(e) => {
            trace(&format!("couldn't open settings window: {e}"));
            None
        }
    }
}

/// Start the background part (used by the status strip if it isn't running).
pub fn start_core() {
    let cwd = std::env::current_dir().unwrap_or_default();
    if let Err(e) = std::process::Command::new(exe_path()).arg("--startup").current_dir(cwd).spawn() {
        trace(&format!("couldn't start the background part: {e}"));
    }
}

/// Dark tray menus (Windows 10 1903+ / 11), to match the app. Uses the same uxtheme switch
/// Windows' own apps use (SetPreferredAppMode = ordinal 135, FlushMenuThemes = 136).
pub fn dark_menus() {
    type SetMode = unsafe extern "system" fn(i32) -> i32;
    type Flush = unsafe extern "system" fn();
    unsafe {
        let lib = LoadLibraryW(wide("uxtheme.dll").as_ptr());
        if lib == 0 {
            return;
        }
        let set = GetProcAddress(lib, 135usize as *const u8);
        if !set.is_null() {
            let f = std::mem::transmute::<*const std::ffi::c_void, SetMode>(set);
            f(2); // ForceDark
        }
        let flush = GetProcAddress(lib, 136usize as *const u8);
        if !flush.is_null() {
            let f = std::mem::transmute::<*const std::ffi::c_void, Flush>(flush);
            f();
        }
    }
}

/// Give Flash Monitors its own taskbar identity (icon and grouping).
pub fn set_app_id() {
    let id = wide("FlashMonitors.App");
    unsafe {
        SetCurrentProcessExplicitAppUserModelID(id.as_ptr());
    }
}
